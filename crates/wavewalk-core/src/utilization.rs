// SPDX-License-Identifier: GPL-3.0-or-later

//! How busy the channels are. The three values come from different sources and
//! are never mixed: what an access point reports, what the adapter measures,
//! and an estimate of the time that beacons take.

use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use wavewalk_ie::{Band, Data, Element, Rate};

use crate::ChannelSurvey;

/// Shorter readings say too little.
const MIN_ACTIVE_MS: u64 = 10;
const TU_US: f64 = 1024.0;
/// Frame header, the fixed part of a beacon, and the checksum.
const FRAME_BYTES: usize = 24 + 12 + 4;

/// Measured by the adapter while it listened to a channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    /// Busy time by active time, from 0 to 1.
    pub share: f64,
    pub at: SystemTime,
}

/// Works out the share from counters that only grow.
#[derive(Debug, Clone, Default)]
pub(crate) struct Meter {
    /// Active and busy time of the reading to compare with.
    before: BTreeMap<u32, (u64, u64)>,
    measured: BTreeMap<u32, Measured>,
}

impl Meter {
    /// Values older than `keep` are dropped, because they do not tell about
    /// the present.
    pub fn update(&mut self, surveys: &[ChannelSurvey], now: SystemTime, keep: Option<Duration>) {
        for survey in surveys {
            let (Some(active), Some(busy)) = (survey.active_ms, survey.busy_ms) else {
                continue;
            };
            let mhz = survey.frequency_mhz;
            let Some((active_before, busy_before)) = self.before.get(&mhz).copied() else {
                self.before.insert(mhz, (active, busy));
                continue;
            };
            let change = active
                .checked_sub(active_before)
                .zip(busy.checked_sub(busy_before));
            match change {
                // Wait for more.
                Some((active_ms, _)) if active_ms < MIN_ACTIVE_MS => continue,
                Some((active_ms, busy_ms)) if busy_ms <= active_ms => {
                    // Both are far below the limit of exact numbers.
                    let share = busy_ms as f64 / active_ms as f64;
                    self.measured.insert(mhz, Measured { share, at: now });
                }
                // The counters started again, or make no sense.
                _ => {
                    self.measured.remove(&mhz);
                }
            }
            self.before.insert(mhz, (active, busy));
        }
        self.measured.retain(|_, m| match now.duration_since(m.at) {
            Ok(age) => keep.is_none_or(|keep| age < keep),
            // The clock was set back.
            Err(_) => false,
        });
    }

    pub fn measured(&self) -> &BTreeMap<u32, Measured> {
        &self.measured
    }
}

/// The share of time that the beacons of one network take, from 0 to 1. An
/// estimate: the rate is assumed to be the lowest one that all clients must
/// support. `None` if a part of it is not known.
pub(crate) fn beacon_airtime(
    beacon_bytes: usize,
    elements: &[Element],
    band: Option<Band>,
    interval_tu: Option<u16>,
) -> Option<f64> {
    let half_mbps = elements
        .iter()
        .filter_map(|e| match &e.data {
            Data::Rates(rates) | Data::ExtendedRates(rates) => Some(rates),
            _ => None,
        })
        .flatten()
        .filter_map(|rate| match rate {
            Rate::Legacy {
                half_mbps,
                basic: true,
            } if *half_mbps > 0 => Some(*half_mbps),
            _ => None,
        })
        .min()?;
    let interval_us = f64::from(interval_tu.filter(|tu| *tu > 0)?) * TU_US;
    let bits = 8.0 * f64::from(u16::try_from(beacon_bytes + FRAME_BYTES).ok()?);
    let mbps = f64::from(half_mbps) / 2.0;
    let duration_us = if matches!(half_mbps, 2 | 4 | 11 | 22) {
        // 802.11b, with the long preamble.
        192.0 + bits / mbps
    } else {
        // Symbols of 4 µs, with 22 bits of overhead.
        let symbols = ((bits + 22.0) / (mbps * 4.0)).ceil();
        let pause = if band? == Band::Ghz2 { 6.0 } else { 0.0 };
        20.0 + 4.0 * symbols + pause
    };
    Some((duration_us / interval_us).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavewalk_ie::decode;

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + seconds)
    }

    fn survey(mhz: u32, active_ms: Option<u64>, busy_ms: Option<u64>) -> ChannelSurvey {
        ChannelSurvey {
            frequency_mhz: mhz,
            noise_dbm: None,
            active_ms,
            busy_ms,
        }
    }

    fn shares(meter: &Meter) -> Vec<(u32, f64)> {
        let measured = meter.measured().iter();
        measured.map(|(mhz, m)| (*mhz, m.share)).collect()
    }

    #[test]
    fn the_change_between_two_readings_counts() {
        let mut meter = Meter::default();
        meter.update(&[survey(2412, Some(1000), Some(900))], at(0), None);
        assert_eq!(shares(&meter), [], "one reading is not enough");
        meter.update(&[survey(2412, Some(1100), Some(925))], at(10), None);
        assert_eq!(shares(&meter), [(2412, 0.25)]);
        // The adapter did not listen there, or hardly.
        meter.update(&[survey(2412, Some(1104), Some(929))], at(20), None);
        assert_eq!(shares(&meter), [(2412, 0.25)]);
        meter.update(&[survey(2412, Some(1200), Some(925))], at(30), None);
        assert_eq!(shares(&meter), [(2412, 0.0)], "a real zero");
    }

    #[test]
    fn missing_or_strange_counters_give_no_value() {
        let mut meter = Meter::default();
        for seconds in 0..3 {
            let active = 1000 + 100 * seconds;
            let surveys = [
                survey(2412, Some(active), None),
                survey(2437, None, Some(active)),
                // Busy for longer than active.
                survey(2462, Some(active), Some(3 * active)),
                // Counters that start again.
                survey(5180, Some(5000 - active), Some(1)),
            ];
            meter.update(&surveys, at(seconds), None);
            assert_eq!(shares(&meter), []);
        }
    }

    #[test]
    fn old_values_are_dropped() {
        let mut meter = Meter::default();
        let keep = Some(Duration::from_secs(60));
        meter.update(&[survey(2412, Some(0), Some(0))], at(0), keep);
        meter.update(&[survey(2412, Some(100), Some(50))], at(10), keep);
        meter.update(&[], at(60), keep);
        assert_eq!(shares(&meter).len(), 1);
        meter.update(&[], at(70), keep);
        assert_eq!(shares(&meter), []);
        meter.update(&[survey(2412, Some(200), Some(50))], at(80), keep);
        meter.update(&[], at(5), keep);
        assert_eq!(shares(&meter), [], "the clock was set back");
    }

    #[test]
    fn beacons() {
        let airtime = |elements: &[u8], band, interval| {
            beacon_airtime(260, &decode(elements), Some(band), interval)
        };
        let close = |value: Option<f64>, us: f64| {
            let value = value.unwrap() * 102_400.0;
            assert!((value - us).abs() < 0.01, "{value} {us}");
        };
        // 300 bytes at 1 Mbit/s: 192 + 2400 µs.
        close(airtime(&[1, 2, 0x82, 0x96], Band::Ghz2, Some(100)), 2592.0);
        // At 6 Mbit/s: 101 symbols of 24 bits.
        close(airtime(&[1, 2, 0x8c, 0x98], Band::Ghz5, Some(100)), 424.0);
        close(airtime(&[1, 2, 0x8c, 0x98], Band::Ghz2, Some(100)), 430.0);
        let double = airtime(&[1, 1, 0x82], Band::Ghz2, Some(50));
        close(double.map(|share| share / 2.0), 2592.0);
    }

    #[test]
    fn beacons_without_enough_data() {
        let airtime = |elements: &[u8], band, interval| {
            beacon_airtime(260, &decode(elements), band, interval)
        };
        let ghz2 = Some(Band::Ghz2);
        assert_eq!(airtime(&[], ghz2, Some(100)), None, "no rates");
        assert_eq!(airtime(&[1, 1, 0x02], ghz2, Some(100)), None, "none basic");
        assert_eq!(airtime(&[1, 1, 0x80], ghz2, Some(100)), None, "rate 0");
        assert_eq!(airtime(&[1, 1, 0x82], ghz2, None), None);
        assert_eq!(airtime(&[1, 1, 0x82], ghz2, Some(0)), None);
        assert_eq!(airtime(&[1, 1, 0x8c], None, Some(100)), None);
    }
}
