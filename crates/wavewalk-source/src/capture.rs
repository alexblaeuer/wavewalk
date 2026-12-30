// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads PCAP and PCAPNG files.

use std::{
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

use pcap_file::{
    DataLink,
    pcap::PcapReader,
    pcapng::{PcapNgReader, blocks::block_common::Block},
};
use wavewalk_core::Snapshot;

use crate::{
    Refresh, ScanSource, SourceError, SourceKind,
    frame::{Packet, read_plain, read_radiotap},
};

const PCAPNG_MAGIC: [u8; 4] = [0x0a, 0x0d, 0x0d, 0x0a];
/// Networks per part, so that a large file needs little memory.
const PART: usize = 5000;
/// The largest packet or block that can be read.
const BUFFER: usize = 1 << 20;

type Input = Box<dyn Read + Send>;

/// Reads beacons and probe responses from a capture file, one part with each
/// refresh, until [`Refresh::EndOfData`].
pub struct CaptureSource {
    reader: Reader,
    snapshot: Snapshot,
    /// Packets with a link type that can be read.
    usable: usize,
    /// One of the link types that cannot be read.
    unusable: Option<u32>,
    at_end: bool,
    is_incomplete: bool,
}

enum Reader {
    Pcap(PcapReader<Input>),
    PcapNg(PcapNgReader<Input>),
}

/// The next packet, or what else came.
enum Next {
    Packet(Packet, Option<SystemTime>),
    /// Not a packet.
    Nothing,
    WrongLinkType(u32),
    End,
    /// The rest of the file cannot be read.
    Broken,
}

impl CaptureSource {
    pub fn open(path: &Path) -> Result<Self, SourceError> {
        let file = File::open(path).map_err(|e| SourceError::File(e.to_string()))?;
        Self::new(file)
    }

    pub fn new(mut input: impl Read + Send + 'static) -> Result<Self, SourceError> {
        let mut magic = [0; 4];
        input.read_exact(&mut magic).map_err(|e| match e.kind() {
            io::ErrorKind::UnexpectedEof => SourceError::NotACapture,
            _ => SourceError::File(e.to_string()),
        })?;
        let input: Input = Box::new(Cursor::new(magic).chain(input));
        let reader = if magic == PCAPNG_MAGIC {
            PcapNgReader::with_capacity(input, BUFFER)
                .map(Reader::PcapNg)
                .map_err(|e| open_error(&e))?
        } else {
            PcapReader::with_capacity(input, BUFFER)
                .map(Reader::Pcap)
                .map_err(|e| open_error(&e))?
        };
        Ok(Self {
            reader,
            snapshot: empty(SystemTime::UNIX_EPOCH),
            usable: 0,
            unusable: None,
            at_end: false,
            is_incomplete: false,
        })
    }

    /// The file is cut off or damaged, and a part of it could not be read.
    pub fn is_incomplete(&self) -> bool {
        self.is_incomplete
    }
}

/// Tells a file that cannot be read from one with the wrong content.
fn open_error(error: &dyn std::error::Error) -> SourceError {
    match error.source().and_then(|e| e.downcast_ref::<io::Error>()) {
        Some(e) if e.kind() != io::ErrorKind::UnexpectedEof => SourceError::File(e.to_string()),
        _ => SourceError::NotACapture,
    }
}

fn empty(taken_at: SystemTime) -> Snapshot {
    Snapshot {
        taken_at,
        observations: Vec::new(),
        surveys: Vec::new(),
        skipped: 0,
    }
}

impl ScanSource for CaptureSource {
    fn kind(&self) -> SourceKind {
        SourceKind::File
    }

    /// Reads the next part. It is smaller if `timeout` ends before.
    fn refresh(&mut self, timeout: Duration) -> Result<Refresh, SourceError> {
        let begin = Instant::now();
        self.snapshot = empty(self.snapshot.taken_at);
        if self.at_end {
            return Ok(Refresh::EndOfData);
        }
        while self.snapshot.observations.len() < PART {
            match self.reader.next() {
                Next::Packet(packet, at) => {
                    self.usable += 1;
                    if let Some(at) = at {
                        self.snapshot.taken_at = self.snapshot.taken_at.max(at);
                    }
                    match packet {
                        Packet::Network(seen) => self.snapshot.observations.push(*seen),
                        Packet::Damaged => self.snapshot.skipped += 1,
                        Packet::Other => {}
                    }
                }
                Next::Nothing => {}
                Next::WrongLinkType(link_type) => self.unusable = Some(link_type),
                Next::Broken => {
                    self.is_incomplete = true;
                    self.at_end = true;
                    self.snapshot.skipped += 1;
                    break;
                }
                Next::End => {
                    self.at_end = true;
                    break;
                }
            }
            if begin.elapsed() >= timeout {
                break;
            }
        }
        if let (true, 0, Some(link_type)) = (self.at_end, self.usable, self.unusable) {
            return Err(SourceError::NoWifiPackets(link_type));
        }
        Ok(Refresh::Completed { channels: None })
    }

    fn snapshot(&mut self) -> Result<Snapshot, SourceError> {
        Ok(self.snapshot.clone())
    }
}

impl Reader {
    fn next(&mut self) -> Next {
        match self {
            Self::Pcap(reader) => next_pcap(reader),
            Self::PcapNg(reader) => next_pcapng(reader),
        }
    }
}

fn next_pcap(reader: &mut PcapReader<Input>) -> Next {
    let header = reader.header();
    let packet = match reader.next_raw_packet() {
        None => return Next::End,
        Some(Err(_)) => return Next::Broken,
        Some(Ok(packet)) => packet,
    };
    let at = match packet.try_into_pcap_packet(header.ts_resolution, header.snaplen) {
        Ok(packet) => {
            let is_cut = packet.orig_len() > packet.len();
            return next_packet(
                header.datalink,
                packet.data(),
                time(packet.timestamp()),
                is_cut,
            );
        }
        Err(_) => None,
    };
    Next::Packet(Packet::Damaged, at)
}

fn next_pcapng(reader: &mut PcapNgReader<Input>) -> Next {
    let (block, state) = match reader.next_raw_block() {
        None => return Next::End,
        Some(Err(_)) => return Next::Broken,
        Some(Ok(block)) => block,
    };
    let (interface, data, original_len, at) = match block.try_into_block(state) {
        Ok(Block::EnhancedPacket(p)) => (p.interface_id, p.data, p.original_len, time(p.timestamp)),
        Ok(Block::Packet(p)) => (
            p.interface_id.into(),
            p.data,
            p.original_len,
            time(p.timestamp),
        ),
        // Always from the first interface, and without a time.
        Ok(Block::SimplePacket(p)) => (0, p.data, p.original_len, None),
        Ok(_) => return Next::Nothing,
        Err(_) => return Next::Packet(Packet::Damaged, None),
    };
    let interface = usize::try_from(interface)
        .ok()
        .and_then(|i| state.interfaces().get(i));
    match interface {
        Some(interface) => {
            let is_cut = usize::try_from(original_len).is_ok_and(|len| len > data.len());
            next_packet(interface.linktype, &data, at, is_cut)
        }
        None => Next::Packet(Packet::Damaged, at),
    }
}

fn next_packet(link: DataLink, data: &[u8], at: Option<SystemTime>, is_cut: bool) -> Next {
    // The upper bits can hold the length of the checksum.
    let link_type = u32::from(link) & 0x03ff_ffff;
    let packet = match link_type {
        105 => read_plain(data, at),
        127 => read_radiotap(data, at),
        _ => return Next::WrongLinkType(link_type),
    };
    // Some captures keep only the start of each packet. That is fine for all
    // but those needed here: their elements would be incomplete.
    let packet = match packet {
        Packet::Network(_) if is_cut => Packet::Damaged,
        packet => packet,
    };
    Next::Packet(packet, at)
}

fn time(since_epoch: Duration) -> Option<SystemTime> {
    SystemTime::UNIX_EPOCH.checked_add(since_epoch)
}
