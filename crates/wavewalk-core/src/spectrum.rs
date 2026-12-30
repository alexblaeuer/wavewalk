// SPDX-License-Identifier: GPL-3.0-or-later

//! Which frequencies the channels take.

use wavewalk_ie::{Band, Channel, Width};

/// The ranges in MHz that a network occupies, from low to high. More than one
/// for 80+80 MHz, or if parts are left out ("puncturing").
pub fn occupied(channel: &Channel) -> Vec<(u32, u32)> {
    let part = match channel.width {
        Width::Mhz80Plus80 => 80,
        other => u32::from(other.mhz()),
    };
    let around = |center: u32| {
        let low = center.saturating_sub(part / 2);
        (low, low + part)
    };
    let (low, high) = around(channel.center_mhz);
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    let mut disabled = channel.disabled_subchannels;
    for start in (low..high).step_by(20) {
        if disabled & 1 == 0 {
            match ranges.last_mut() {
                Some(last) if last.1 == start => last.1 = start + 20,
                _ => ranges.push((start, start + 20)),
            }
        }
        disabled >>= 1;
    }
    ranges.extend(channel.second_center_mhz.map(around));
    ranges.sort_unstable();
    ranges
}

/// The range of a band, with room for its outermost channels.
pub fn band_range(band: Band) -> (u32, u32) {
    match band {
        Band::Ghz2 => (2400, 2496),
        Band::Ghz5 => (5170, 5895),
        Band::Ghz6 => (5925, 7125),
    }
}

/// The 20 MHz channels of a band as number and center in MHz. This is the
/// numbering, not what is allowed in some country.
pub fn channels(band: Band) -> impl Iterator<Item = (u8, u32)> {
    let numbers: Vec<u8> = match band {
        Band::Ghz2 => (1..=14).collect(),
        Band::Ghz5 => (36..=64)
            .step_by(4)
            .chain((100..=144).step_by(4))
            .chain((149..=177).step_by(4))
            .collect(),
        Band::Ghz6 => (1..=233).step_by(4).collect(),
    };
    numbers
        .into_iter()
        .map(move |number| (number, band.frequency(number)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(width: Width, center_mhz: u32) -> Channel {
        Channel {
            primary_mhz: center_mhz,
            width,
            center_mhz,
            second_center_mhz: None,
            disabled_subchannels: 0,
        }
    }

    #[test]
    fn ranges() {
        assert_eq!(occupied(&channel(Width::Mhz20, 2412)), [(2402, 2422)]);
        assert_eq!(occupied(&channel(Width::Mhz80, 5210)), [(5170, 5250)]);
        let mut split = channel(Width::Mhz80Plus80, 5530);
        split.second_center_mhz = Some(5210);
        assert_eq!(occupied(&split), [(5170, 5250), (5490, 5570)]);
    }

    #[test]
    fn left_out_parts_are_not_occupied() {
        let mut punctured = channel(Width::Mhz80, 5210);
        punctured.disabled_subchannels = 0b0010;
        assert_eq!(occupied(&punctured), [(5170, 5190), (5210, 5250)]);
        punctured.disabled_subchannels = u16::MAX;
        assert_eq!(occupied(&punctured), []);
    }

    #[test]
    fn channels_lie_in_their_band() {
        for (band, count) in [(Band::Ghz2, 14), (Band::Ghz5, 28), (Band::Ghz6, 59)] {
            let (low, high) = band_range(band);
            let all: Vec<_> = channels(band).collect();
            assert_eq!(all.len(), count);
            for (number, mhz) in all {
                assert_eq!(wavewalk_ie::channel_number(mhz), Some(number.into()));
                assert!(low <= mhz - 10 && mhz + 10 <= high, "{band} {number}");
            }
        }
    }
}
