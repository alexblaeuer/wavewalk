// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the generated captures into the model.

#![allow(clippy::expect_used)]

use std::{
    io::Cursor,
    path::Path,
    time::{Duration, SystemTime},
};

use wavewalk_core::{Bssid, Limits, Network, NetworkList};
use wavewalk_source::{CaptureSource, Refresh, ScanSource, SourceError, SourceKind};

const RADIOTAP: &[u8] = include_bytes!("../samples/radiotap.pcap");
const PLAIN: &[u8] = include_bytes!("../samples/plain.pcapng");

/// The merged networks, and whether the file was incomplete.
fn read(mut source: CaptureSource) -> Result<(NetworkList, bool), SourceError> {
    let mut list = NetworkList::new(Limits::file());
    while source.refresh(Duration::MAX)? != Refresh::EndOfData {
        list.update(source.snapshot()?);
    }
    Ok((list, source.is_incomplete()))
}

fn read_bytes(bytes: &[u8]) -> Result<(NetworkList, bool), SourceError> {
    read(CaptureSource::new(Cursor::new(bytes.to_vec()))?)
}

fn describe(n: &Network) -> String {
    let text = |value: Option<String>| value.unwrap_or("-".into());
    format!(
        "{} | {} | {} | {} | {} | {} | {}",
        n.ssid().expect("a name"),
        text(n.frequency_mhz.map(|f| f.to_string())),
        text(n.signal.and_then(|s| s.dbm()).map(|s| s.to_string())),
        text(n.snr_db().map(|s| s.to_string())),
        text(n.summary.channel.map(|c| c.width.to_string())),
        n.summary.security,
        n.history.len(),
    )
}

#[test]
fn radiotap_capture_gives_the_expected_networks() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/radiotap.pcap");
    let source = CaptureSource::open(&path).expect("a capture");
    assert_eq!(source.kind(), SourceKind::File);
    let (list, is_incomplete) = read(source).expect("a readable capture");
    let networks: Vec<_> = list.iter().map(describe).collect();
    // Name, frequency, signal, signal to noise, width, security, history.
    let expected = [
        "Old Cafe | 2412 | -41 | 54 | 20 MHz | Open | 11",
        "Secret | 2462 | -44 | - | 20 MHz | WEP | 11",
        "Mixed, ümläut | 2437 | -46 | 49 | 40 MHz | WPA/WPA2 Personal | 10",
        "Office | 5220 | -49 | - | 80 MHz | WPA2 Enterprise | 10",
        "Home | 5180 | -52 | 43 | 160 MHz | WPA2/WPA3 Personal | 10",
        "Home 2 | 5260 | -55 | - | 160 MHz | WPA2 Personal | 10",
        "Split | 5180 | -58 | 37 | 80+80 MHz | WPA2 Personal | 10",
        "Library | 2412 | -61 | - | 20 MHz | Enhanced Open | 10",
        "Library open | 2412 | -64 | 31 | 20 MHz | Open | 10",
        "Six | 6135 | -67 | - | 160 MHz | WPA3 Personal | 10",
        "Seven | 6135 | -70 | 25 | 320 MHz | WPA3 Personal | 10",
        "Seven | 5180 | -73 | - | 160 MHz | WPA2/WPA3 Personal | 10",
    ];
    assert_eq!(networks, expected);
    assert_eq!(list.skipped(), 4);
    assert!(!is_incomplete);

    let hidden = list
        .get(Bssid([0, 0, 0x5e, 0, 0x53, 1]))
        .expect("a network");
    assert!(hidden.is_hidden(), "though a probe response told the name");
    assert_eq!(hidden.vendor, Some("ICANN, IANA Department"));
}

#[test]
fn times_are_those_of_the_capture() {
    let (list, _) = read_bytes(RADIOTAP).expect("a capture");
    let network = list
        .get(Bssid([0, 0, 0x5e, 0, 0x53, 4]))
        .expect("a network");
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600);
    let offsets: Vec<_> = network
        .history
        .iter()
        .map(|s| s.at.duration_since(start).expect("later").as_millis())
        .collect();
    let expected: Vec<_> = (0..10).map(|second| second * 1000 + 40).collect();
    assert_eq!(offsets, expected);
}

#[test]
fn plain_capture_gives_the_same_networks() {
    let (plain, is_incomplete) = read_bytes(PLAIN).expect("a capture");
    let (radiotap, _) = read_bytes(RADIOTAP).expect("a capture");
    assert_eq!(
        (plain.len(), plain.skipped(), is_incomplete),
        (12, 0, false)
    );
    for (a, b) in plain.iter().zip(radiotap.iter()) {
        assert_eq!(a.summary, b.summary);
        assert_eq!(a.frequency_mhz, b.frequency_mhz);
        assert_eq!((a.signal, a.noise_dbm), (None, None));
    }
}

#[test]
fn cut_off_file_gives_what_is_there() {
    for (bytes, half) in [(RADIOTAP, 12_000), (PLAIN, 1500)] {
        let (list, is_incomplete) = read_bytes(&bytes[..half]).expect("a capture");
        assert!(is_incomplete && !list.is_empty());
        assert_eq!(list.skipped(), 1);
    }
}

#[test]
fn unsuitable_files_are_explained() {
    let error = |bytes: &[u8]| read_bytes(bytes).expect_err("an error");
    assert_eq!(error(b""), SourceError::NotACapture);
    assert_eq!(
        error(b"%PDF-1.7 and so on, long enough"),
        SourceError::NotACapture
    );
    assert_eq!(error(&RADIOTAP[..10]), SourceError::NotACapture);
    // The same file, but declared as Ethernet.
    let mut ethernet = RADIOTAP.to_vec();
    ethernet[20] = 1;
    assert_eq!(error(&ethernet), SourceError::NoWifiPackets(1));
    assert!(matches!(
        CaptureSource::open(Path::new("/nonexistent.pcap")).err(),
        Some(SourceError::File(_))
    ));
}

#[test]
fn damaged_files_do_not_panic() {
    // A small stand-in for the fuzzer, which needs a nightly toolchain.
    for (bytes, step) in [(RADIOTAP, 211), (PLAIN, 13)] {
        for i in (0..bytes.len()).step_by(step) {
            let mut bytes = bytes.to_vec();
            bytes[i] ^= 0xff;
            let _ = read_bytes(&bytes);
        }
    }
}
