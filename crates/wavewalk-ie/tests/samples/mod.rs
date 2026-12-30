// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the format of `samples/beacons.txt`.

#![allow(clippy::expect_used)]

pub struct Sample {
    pub name: String,
    pub frequency_mhz: u32,
    pub capability: u16,
    pub elements: Vec<u8>,
}

pub fn read(text: &str) -> Vec<Sample> {
    let mut samples: Vec<Sample> = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if let Some(name) = line.strip_prefix("= ") {
            samples.push(Sample {
                name: name.into(),
                frequency_mhz: 0,
                capability: 0,
                elements: Vec::new(),
            });
        } else if let Some(sample) = samples.last_mut() {
            if let Some(value) = line.strip_prefix("frequency ") {
                sample.frequency_mhz = value.parse().expect("a frequency");
            } else if let Some(value) = line.strip_prefix("capability ") {
                sample.capability = u16::from_str_radix(value, 16).expect("a hex number");
            } else {
                sample.elements.extend(
                    line.as_bytes()
                        .chunks(2)
                        .map(|pair| str::from_utf8(pair).expect("hex"))
                        .map(|pair| u8::from_str_radix(pair, 16).expect("hex")),
                );
            }
        }
    }
    samples
}
