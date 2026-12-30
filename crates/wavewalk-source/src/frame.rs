// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads beacons and probe responses from captured packets.

use std::time::SystemTime;

use wavewalk_core::{Bssid, ElementsFrom, Observation, Signal};
use wavewalk_ie::{decode, primary_frequency};

/// What a packet turned out to be.
#[derive(Debug, PartialEq, Eq)]
pub enum Packet {
    Network(Box<Observation>),
    /// Valid, but it does not describe a network.
    Other,
    Damaged,
}

/// What the capturing radio noted about a packet.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Radio {
    frequency_mhz: Option<u32>,
    signal_dbm: Option<i8>,
    noise_dbm: Option<i8>,
    has_checksum: bool,
    bad_checksum: bool,
}

/// A packet with a radiotap header (link type 127).
pub fn read_radiotap(packet: &[u8], at: Option<SystemTime>) -> Packet {
    let Some((radio, frame)) = radiotap(packet) else {
        return Packet::Damaged;
    };
    if radio.bad_checksum {
        return Packet::Damaged;
    }
    read(frame, radio, at)
}

/// A packet without any header (link type 105).
pub fn read_plain(frame: &[u8], at: Option<SystemTime>) -> Packet {
    read(frame, Radio::default(), at)
}

/// Of the many fields, only the first seven matter. All others come later, so
/// they need not be known.
fn radiotap(packet: &[u8]) -> Option<(Radio, &[u8])> {
    let &[version, _, len_low, len_high, ..] = packet else {
        return None;
    };
    if version != 0 {
        return None;
    }
    let len = usize::from(u16::from_le_bytes([len_low, len_high]));
    let (header, frame) = packet.split_at_checked(len)?;

    // A list of bit masks, where the highest bit says that one more follows.
    let mut position = 4;
    let first = u32_at(header, position)?;
    let mut present = first;
    while present & 1 << 31 != 0 {
        position += 4;
        present = u32_at(header, position)?;
    }
    position += 4;

    let mut radio = Radio::default();
    // Size and alignment of the fields for bits 0 to 6.
    let layout = [(8, 8), (1, 1), (1, 1), (4, 2), (2, 1), (1, 1), (1, 1)];
    for (bit, (size, alignment)) in layout.into_iter().enumerate() {
        if first & 1 << bit == 0 {
            continue;
        }
        position = usize::next_multiple_of(position, alignment);
        let field = header.get(position..position + size)?;
        position += size;
        match (bit, field) {
            (1, &[flags]) => {
                radio.has_checksum = flags & 0x10 != 0;
                radio.bad_checksum = flags & 0x40 != 0;
            }
            (3, &[low, high, ..]) => {
                radio.frequency_mhz = Some(u16::from_le_bytes([low, high]).into());
            }
            (5, &[value]) => radio.signal_dbm = Some(i8::from_le_bytes([value])),
            (6, &[value]) => radio.noise_dbm = Some(i8::from_le_bytes([value])),
            _ => {}
        }
    }
    Some((radio, frame))
}

fn u32_at(bytes: &[u8], position: usize) -> Option<u32> {
    let bytes = bytes.get(position..)?.first_chunk()?;
    Some(u32::from_le_bytes(*bytes))
}

fn read(frame: &[u8], radio: Radio, at: Option<SystemTime>) -> Packet {
    let Some(&[control, flags]) = frame.first_chunk() else {
        return Packet::Damaged;
    };
    // Version 0, type management.
    let elements_from = match control {
        0x80 => ElementsFrom::Beacon,
        0x50 => ElementsFrom::ProbeResponse,
        _ => return Packet::Other,
    };
    let frame = without_checksum(frame, radio.has_checksum);
    // Bit 7: four more bytes in the header.
    let header_len = if flags & 0x80 != 0 { 28 } else { 24 };
    let parsed = (|| {
        let (header, body) = frame.split_at_checked(header_len)?;
        let bssid = Bssid(*header.get(16..)?.first_chunk()?);
        // Time stamp, interval, capabilities.
        let (&[_, _, _, _, _, _, _, _, i0, i1, c0, c1], elements) = body.split_first_chunk()?;
        (!bssid.is_group()).then_some((bssid, [i0, i1], [c0, c1], elements))
    })();
    let Some((bssid, interval, capability, elements)) = parsed else {
        return Packet::Damaged;
    };
    Packet::Network(Box::new(Observation {
        bssid,
        frequency_mhz: primary_frequency(&decode(elements), radio.frequency_mhz),
        signal: radio
            .signal_dbm
            .map(|dbm| Signal::Mbm(i32::from(dbm) * 100)),
        noise_dbm: radio.noise_dbm,
        seen_at: at,
        associated: false,
        beacon_interval_tu: Some(u16::from_le_bytes(interval)),
        capability: Some(u16::from_le_bytes(capability)),
        elements: elements.to_vec(),
        elements_from,
        beacon_elements: None,
    }))
}

/// Frames may end with a checksum, and files do not always tell. If the last
/// four bytes are the right checksum of the others, that is what they are.
fn without_checksum(frame: &[u8], is_known: bool) -> &[u8] {
    match frame.split_last_chunk::<4>() {
        Some((frame, checksum)) if is_known || crc32(frame) == u32::from_le_bytes(*checksum) => {
            frame
        }
        _ => frame,
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beacon() -> Vec<u8> {
        let mut frame = vec![0x80, 0, 0, 0];
        frame.extend([0xff; 6]);
        frame.extend([2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 1, 0, 0]);
        frame.extend([0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0x11, 0]);
        frame.extend(b"\0\x02Hi\x03\x01\x06");
        frame
    }

    /// Time stamp, flags, rate, channel, signal, noise.
    fn header(flags: u8) -> Vec<u8> {
        let mut h = vec![0, 0, 24, 0, 0x6f, 0, 0, 0];
        h.extend([0; 8]);
        h.extend([flags, 2, 0x8a, 0x09, 0xa0, 0, 0xc4, 0xa1]);
        h
    }

    fn network(packet: Packet) -> Observation {
        match packet {
            Packet::Network(network) => *network,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn checksum_function() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn plain_beacon() {
        let seen = network(read_plain(&beacon(), None));
        assert_eq!(seen.bssid, Bssid([2, 0, 0, 0, 0, 1]));
        assert_eq!(seen.frequency_mhz, Some(2437), "from the elements");
        assert_eq!(
            (seen.signal, seen.noise_dbm, seen.seen_at),
            (None, None, None)
        );
        assert_eq!(seen.capability, Some(0x11));
        assert_eq!(seen.elements, b"\0\x02Hi\x03\x01\x06");
    }

    #[test]
    fn checksum_is_removed() {
        let mut frame = beacon();
        frame.extend(crc32(&frame).to_le_bytes());
        assert_eq!(network(read_plain(&frame, None)).elements.len(), 7);
        let packet = [header(0x10), beacon(), vec![1, 2, 3, 4]].concat();
        assert_eq!(network(read_radiotap(&packet, None)).elements.len(), 7);
    }

    #[test]
    fn radiotap_values() {
        let seen = network(read_radiotap(&[header(0), beacon()].concat(), None));
        assert_eq!(seen.signal, Some(Signal::Mbm(-6000)));
        assert_eq!(seen.noise_dbm, Some(-95));
        // Tuned to channel 7, but the access point says 6.
        assert_eq!(seen.frequency_mhz, Some(2437));
    }

    #[test]
    fn more_masks_come_before_the_fields() {
        // Two masks; then flags, one byte to align, channel and signal.
        let mut packet = vec![0, 0, 19, 0, 0x2a, 0, 0, 0x80, 0x20, 0, 0, 0];
        packet.extend([0, 0, 0x85, 0x09, 0xa0, 0, 0xc4]);
        packet.extend(beacon());
        assert_eq!(
            network(read_radiotap(&packet, None)).signal,
            Some(Signal::Mbm(-6000))
        );
    }

    #[test]
    fn damaged_packets() {
        let good = [header(0), beacon()].concat();
        // Up to the end of the fixed part.
        for len in 0..24 + 36 {
            assert_eq!(read_radiotap(&good[..len], None), Packet::Damaged, "{len}");
        }
        assert_eq!(
            read_radiotap(&[header(0x40), beacon()].concat(), None),
            Packet::Damaged
        );
        let mut group = beacon();
        group[16] = 1;
        assert_eq!(read_plain(&group, None), Packet::Damaged);
        // Masks without end.
        let endless = [vec![0, 0, 64, 0], vec![0xff; 60]].concat();
        assert_eq!(read_radiotap(&endless, None), Packet::Damaged);
    }

    #[test]
    fn other_frames_are_not_damaged() {
        assert_eq!(read_plain(&[0x88, 0x40, 0, 0], None), Packet::Other);
        assert_eq!(read_plain(&[0xd4, 0], None), Packet::Other);
    }
}
