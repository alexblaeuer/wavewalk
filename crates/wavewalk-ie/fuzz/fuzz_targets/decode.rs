// SPDX-License-Identifier: GPL-3.0-or-later

#![no_main]

use libfuzzer_sys::fuzz_target;
use wavewalk_ie::{Data, Summary, decode};

fuzz_target!(|data: &[u8]| {
    let elements = decode(data);
    let raw: Vec<u8> = elements.iter().flat_map(|e| e.raw.clone()).collect();
    assert_eq!(raw, data, "nothing may be lost");
    for element in &elements {
        element.name();
        if let Data::MultipleBssid(group) = &element.data {
            group.bssid([0xff; 6], 255);
        }
    }
    for frequency in [0, 2412, 5180, 6135, u32::MAX] {
        let summary = Summary::new(&elements, frequency, Some(0x0011));
        let _ = format!("{} {:?}", summary.security, summary);
        if let Some(ssid) = summary.ssid {
            let _ = ssid.to_string();
        }
    }
});
