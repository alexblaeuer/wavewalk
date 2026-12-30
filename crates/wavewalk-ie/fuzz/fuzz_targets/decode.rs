// SPDX-License-Identifier: GPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use wavewalk_ie::{Data, Summary, decode, primary_frequency};

fuzz_target!(|data: &[u8]| {
    let elements = decode(data);
    let raw: Vec<u8> = elements.iter().flat_map(|e| e.raw.clone()).collect();
    assert_eq!(raw, data, "nothing may be lost");
    for element in &elements {
        element.name();
        element.details([0xff; 6]);
        element.hex();
        if let Data::MultipleBssid(group) = &element.data {
            group.bssid([0xff; 6], 255);
        }
    }
    for frequency in [None, Some(0), Some(2412), Some(5180), Some(6135), Some(u32::MAX)] {
        primary_frequency(&elements, frequency);
        let summary = Summary::new(&elements, frequency, Some(0x0011));
        let _ = format!("{} {:?}", summary.security, summary);
        if let Some(ssid) = summary.ssid {
            let _ = ssid.to_string();
        }
    }
});
