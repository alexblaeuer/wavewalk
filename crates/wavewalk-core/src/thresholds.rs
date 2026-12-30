// SPDX-License-Identifier: GPL-3.0-or-later

//! From when on something counts as a problem.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    /// A signal closer to the noise than this is low.
    pub low_snr_db: f64,
    /// Channel use from this on is high.
    pub high_use_percent: f64,
    /// Channels in 5 and 6 GHz that are less wide are narrow.
    pub narrow_below_mhz: u16,
    /// Channels in 2.4 GHz that do not overlap. They depend on the region.
    pub channels_2ghz: Vec<u8>,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            low_snr_db: 20.0,
            high_use_percent: 50.0,
            narrow_below_mhz: 80,
            channels_2ghz: vec![1, 6, 11],
        }
    }
}

impl Thresholds {
    pub const SNR_RANGE: (f64, f64) = (5.0, 60.0);
    pub const USE_RANGE: (f64, f64) = (5.0, 100.0);
    pub const NARROW_WIDTHS: [u16; 3] = [40, 80, 160];

    /// Makes values from a file usable.
    pub fn repair(&mut self) {
        let default = Self::default();
        let clamp = |value: &mut f64, (low, high): (f64, f64), default: f64| {
            *value = if value.is_finite() {
                value.clamp(low, high)
            } else {
                default
            };
        };
        clamp(&mut self.low_snr_db, Self::SNR_RANGE, default.low_snr_db);
        clamp(
            &mut self.high_use_percent,
            Self::USE_RANGE,
            default.high_use_percent,
        );
        if !Self::NARROW_WIDTHS.contains(&self.narrow_below_mhz) {
            self.narrow_below_mhz = default.narrow_below_mhz;
        }
        self.channels_2ghz.retain(|c| (1..=14).contains(c));
        self.channels_2ghz.sort_unstable();
        self.channels_2ghz.dedup();
        if self.channels_2ghz.is_empty() {
            self.channels_2ghz = default.channels_2ghz;
        }
    }

    /// Reads a list such as `1, 5, 9, 13`. `None` if it is not one.
    pub fn parse_channels(text: &str) -> Option<Vec<u8>> {
        let parts = text.split([',', ' ', ';']).filter(|part| !part.is_empty());
        let mut channels: Vec<u8> = parts
            .map(|part| part.parse().ok().filter(|c| (1..=14).contains(c)))
            .collect::<Option<_>>()?;
        channels.sort_unstable();
        channels.dedup();
        (!channels.is_empty()).then_some(channels)
    }
}

/// For example `1, 6 and 11`.
pub(crate) fn listed(items: impl IntoIterator<Item = impl ToString>) -> String {
    let mut items: Vec<_> = items.into_iter().map(|i| i.to_string()).collect();
    match items.pop() {
        Some(last) if !items.is_empty() => format!("{} and {last}", items.join(", ")),
        Some(only) => only,
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_from_a_file_are_repaired() {
        let mut bad = Thresholds {
            low_snr_db: f64::NAN,
            high_use_percent: 900.0,
            narrow_below_mhz: 7,
            channels_2ghz: vec![13, 0, 5, 5, 200],
        };
        bad.repair();
        let expected = Thresholds {
            high_use_percent: 100.0,
            channels_2ghz: vec![5, 13],
            ..Thresholds::default()
        };
        assert_eq!(bad, expected);
        bad.channels_2ghz = vec![99];
        bad.repair();
        assert_eq!(bad.channels_2ghz, [1, 6, 11]);
    }

    #[test]
    fn lists_of_channels() {
        let parse = Thresholds::parse_channels;
        assert_eq!(parse("1, 5,9 13"), Some(vec![1, 5, 9, 13]));
        assert_eq!(parse("6; 1 6"), Some(vec![1, 6]));
        for text in ["", " , ", "1, x", "0", "15", "-1"] {
            assert_eq!(parse(text), None, "{text}");
        }
        assert_eq!(listed([1, 6, 11]), "1, 6 and 11");
        assert_eq!(listed([1]), "1");
    }
}
