// SPDX-License-Identifier: GPL-3.0-or-later

//! Decodes the invented networks and checks what is worked out from them.

#![allow(clippy::expect_used)]

mod samples;

use wavewalk_ie::{Data, Summary, channel_number, decode, primary_frequency};

fn describe(summary: &Summary) -> String {
    let channel = summary.channel.expect("a channel");
    let mut center = channel.center_mhz.to_string();
    if let Some(second) = channel.second_center_mhz {
        center += &format!("+{second}");
    }
    let mut flags = String::new();
    for (on, flag) in [
        (summary.roaming_k, 'k'),
        (summary.roaming_v, 'v'),
        (summary.roaming_r, 'r'),
        (summary.has_80211b_rates, 'b'),
        (summary.security.tkip, 't'),
    ] {
        if on {
            flags.push(flag);
        }
    }
    format!(
        "{} | {} | {} | {} @ {center} | {:?} streams | {:.1} | {flags}",
        summary.ssid.as_ref().expect("a name"),
        summary.security,
        summary.generation.expect("a generation"),
        channel.width,
        summary.streams,
        summary.max_rate_mbps.expect("a rate"),
    )
}

#[test]
fn summaries() {
    let samples = samples::read(include_str!("../samples/beacons.txt"));
    let actual: Vec<_> = samples
        .iter()
        .map(|s| {
            let elements = decode(&s.elements);
            assert!(
                elements.iter().all(|e| e.data != Data::Malformed),
                "{}",
                s.name
            );
            describe(&Summary::new(
                &elements,
                Some(s.frequency_mhz),
                Some(s.capability),
            ))
        })
        .collect();
    // The rates are those of the tables in the standard.
    let expected = [
        "Old Cafe | Open | 802.11g | 20 MHz @ 2412 | None streams | 54.0 | b",
        "(hidden) | WEP | 802.11b | 20 MHz @ 2462 | None streams | 11.0 | b",
        "Mixed, ümläut | WPA/WPA2 Personal | Wi-Fi 4 | 40 MHz @ 2427 | Some(2) streams | 300.0 | bt",
        "Office | WPA2 Enterprise | Wi-Fi 5 | 80 MHz @ 5210 | Some(3) streams | 1300.0 | kvr",
        "Home | WPA2/WPA3 Personal | Wi-Fi 6 | 160 MHz @ 5250 | Some(4) streams | 4803.9 | ",
        "Home 2 | WPA2 Personal | Wi-Fi 5 | 160 MHz @ 5250 | Some(4) streams | 3466.7 | ",
        "Split | WPA2 Personal | Wi-Fi 5 | 80+80 MHz @ 5210+5775 | Some(4) streams | 3466.7 | ",
        "Library | Enhanced Open | Wi-Fi 6 | 20 MHz @ 2412 | Some(2) streams | 286.8 | vb",
        "Library open | Open | 802.11g | 20 MHz @ 2412 | None streams | 54.0 | b",
        "Six | WPA3 Personal | Wi-Fi 6E | 160 MHz @ 6185 | Some(2) streams | 2402.0 | ",
        "Seven | WPA3 Personal | Wi-Fi 7 | 320 MHz @ 6265 | Some(2) streams | 5764.7 | ",
        "Seven | WPA2/WPA3 Personal | Wi-Fi 7 | 160 MHz @ 5250 | Some(2) streams | 2882.4 | ",
    ];
    assert_eq!(actual, expected);
}

#[test]
fn channel_that_contradicts_the_frequency_is_not_used() {
    let samples = samples::read(include_str!("../samples/beacons.txt"));
    let home = samples.iter().find(|s| s.name.contains("160")).unwrap();
    // Heard on channel 149, but the elements describe 36 to 64.
    let summary = Summary::new(&decode(&home.elements), Some(5745), None);
    assert_eq!(
        summary.channel.map(|c| c.width.to_string()).as_deref(),
        Some("40 MHz")
    );
    let summary = Summary::new(&decode(&home.elements), Some(60480), None);
    assert_eq!((summary.channel, summary.generation), (None, None));
}

#[test]
fn nothing_known_stays_unknown() {
    let summary = Summary::new(&[], Some(6135), None);
    assert_eq!(summary.channel, None);
    assert_eq!(summary.max_rate_mbps, None);
    assert_eq!(summary.streams, None);
    assert_eq!(summary.generation, None);
    assert_eq!(summary.ssid, None);
}

#[test]
fn damaged_samples_do_not_panic() {
    // A small stand-in for the fuzzer, which needs a nightly toolchain.
    for s in samples::read(include_str!("../samples/beacons.txt")) {
        for element in decode(&s.elements) {
            let is_decoded = !matches!(element.data, Data::Unknown);
            assert_eq!(!element.details([2; 6]).is_empty(), is_decoded);
        }
        for i in 0..s.elements.len() {
            let _ = Summary::new(&decode(&s.elements[..i]), Some(s.frequency_mhz), None);
            for value in [0x00, 0x7f, 0xff] {
                let mut bytes = s.elements.clone();
                bytes[i] = value;
                let elements = decode(&bytes);
                let raw: Vec<u8> = elements.iter().flat_map(|e| e.raw.clone()).collect();
                assert_eq!(raw, bytes, "nothing may be lost");
                let _ = Summary::new(&elements, Some(s.frequency_mhz), Some(s.capability));
                for element in &elements {
                    element.details([0xff; 6]);
                }
            }
        }
    }
}

#[test]
fn channel_numbers() {
    for (mhz, number) in [
        (2412, Some(1)),
        (2484, Some(14)),
        (5180, Some(36)),
        (5935, Some(2)),
        (5955, Some(1)),
        (7115, Some(233)),
        (2414, None),
        (900, None),
    ] {
        assert_eq!(channel_number(mhz), number, "{mhz}");
    }
}

#[test]
fn frequency_from_the_elements() {
    for s in samples::read(include_str!("../samples/beacons.txt")) {
        let elements = decode(&s.elements);
        let truth = Some(s.frequency_mhz);
        assert_eq!(primary_frequency(&elements, None), truth, "{}", s.name);
        // Heard while tuned to the next channel.
        let next = Some(s.frequency_mhz + 5);
        assert_eq!(primary_frequency(&elements, next), truth, "{}", s.name);
    }
    assert_eq!(primary_frequency(&[], None), None);
    assert_eq!(primary_frequency(&[], Some(5180)), Some(5180));
    // A channel number that makes no sense on the band.
    let wrong = decode(&[3, 1, 200]);
    assert_eq!(primary_frequency(&wrong, Some(2412)), Some(2412));
}

#[test]
fn ap_names() {
    let samples = samples::read(include_str!("../samples/ap-names.txt"));
    assert_eq!(samples.len(), 9);
    for s in samples {
        let names: Vec<_> = decode(&s.elements)
            .into_iter()
            .filter_map(|e| match e.data {
                Data::ApName(name) => name.text(),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["Hall 2"], "{}", s.name);
    }
}
