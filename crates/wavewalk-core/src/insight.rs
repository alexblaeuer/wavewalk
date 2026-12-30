// SPDX-License-Identifier: GPL-3.0-or-later

//! What could be better about a network, with evidence and advice.

use std::cmp::Reverse;

use wavewalk_ie::Band;

use crate::{
    Bssid, Row, SecurityClass, Situation, Thresholds, channel_use::number_of, normalize,
    thresholds::listed,
};

/// The least urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Low,
    Medium,
    High,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InsightRule {
    Security,
    LowSnr,
    OverlappingChannel,
    WideChannel,
    HighUse,
    OldRates,
}

/// The texts may hold names from strangers: never read them as markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insight {
    pub rule: InsightRule,
    pub severity: Severity,
    pub bssid: Bssid,
    pub title: String,
    pub evidence: String,
    pub advice: String,
}

/// What a rule says about a network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    Problem(Insight),
    Fine,
    /// The value it needs is missing.
    NotReported,
    /// The rule is about other networks, for example on another band.
    NotConcerned,
}

impl InsightRule {
    pub const ALL: [Self; 6] = [
        Self::Security,
        Self::LowSnr,
        Self::OverlappingChannel,
        Self::WideChannel,
        Self::HighUse,
        Self::OldRates,
    ];

    pub fn severity(self) -> Severity {
        match self {
            Self::Security => Severity::High,
            Self::LowSnr | Self::OverlappingChannel | Self::WideChannel | Self::HighUse => {
                Severity::Medium
            }
            Self::OldRates => Severity::Low,
        }
    }

    pub(crate) fn check(self, row: &Row, thresholds: &Thresholds) -> Verdict {
        let who = who(row);
        let problem = |title: &str, evidence: String, advice: String| {
            Verdict::Problem(Insight {
                rule: self,
                severity: self.severity(),
                bssid: row.bssid,
                title: title.to_owned(),
                evidence,
                advice,
            })
        };
        match self {
            Self::Security => match row.security_class {
                SecurityClass::Unknown | SecurityClass::Other => Verdict::NotReported,
                SecurityClass::Wpa3 | SecurityClass::Wpa2Only | SecurityClass::EnhancedOpen => {
                    Verdict::Fine
                }
                SecurityClass::OpenOrOutdated if row.security == "Open" => problem(
                    "Open network",
                    format!("{who} has no encryption."),
                    "Use a VPN there. The operator could turn on Enhanced Open or a password."
                        .into(),
                ),
                SecurityClass::OpenOrOutdated => problem(
                    "Outdated encryption",
                    if row.has_tkip {
                        format!("{who} uses {} with TKIP.", row.security)
                    } else {
                        format!("{who} uses {}.", row.security)
                    },
                    "Change the access point to WPA2 with AES or to WPA3, or replace it.".into(),
                ),
            },
            Self::LowSnr => match row.snr_db {
                None => Verdict::NotReported,
                Some(snr) if snr >= thresholds.low_snr_db => Verdict::Fine,
                Some(snr) => problem(
                    "Weak signal compared with noise",
                    format!("{who} is only {:.0} dB above the noise.", snr.floor()),
                    "Move closer to the access point, or place it better.".into(),
                ),
            },
            Self::OverlappingChannel => match (row.band(), row.primary_mhz) {
                (None, _) | (_, None) => Verdict::NotReported,
                (Some(Band::Ghz5 | Band::Ghz6), _) => Verdict::NotConcerned,
                (Some(Band::Ghz2), Some(mhz)) => {
                    let usual = &thresholds.channels_2ghz;
                    let center = |number: &u8| Band::Ghz2.frequency(*number);
                    if usual.iter().any(|n| center(n) == mhz) {
                        return Verdict::Fine;
                    }
                    let touched = usual.iter().filter(|n| center(n).abs_diff(mhz) < 20);
                    let touched = listed(touched);
                    let number = number_of(mhz);
                    let what = if touched.is_empty() {
                        format!("which is not one of {}", listed(usual))
                    } else {
                        format!("which overlaps {touched}")
                    };
                    problem(
                        "Overlapping channel",
                        format!("{who} uses channel {number}, {what}."),
                        format!(
                            "Move it to channel {}.",
                            listed(usual).replace(" and ", " or ")
                        ),
                    )
                }
            },
            Self::WideChannel => match (row.band(), &row.channel) {
                (None, _) => Verdict::NotReported,
                (Some(Band::Ghz5 | Band::Ghz6), _) => Verdict::NotConcerned,
                (Some(Band::Ghz2), None) => Verdict::NotReported,
                (Some(Band::Ghz2), Some(channel)) if channel.width.mhz() < 40 => Verdict::Fine,
                (Some(Band::Ghz2), Some(channel)) => problem(
                    "Wide channel in 2.4 GHz",
                    format!(
                        "{who} uses {} around channel {}.",
                        channel.width,
                        number_of(channel.primary_mhz)
                    ),
                    "Set it to 20 MHz. This leaves room for others and is often more reliable."
                        .into(),
                ),
            },
            Self::HighUse => match row.utilization.map(|u| (f64::from(u) / 2.55).round()) {
                None => Verdict::NotReported,
                Some(percent) if percent < thresholds.high_use_percent => Verdict::Fine,
                Some(percent) => {
                    let place = match row.channel_number() {
                        Some(number) => format!("Channel {number}"),
                        None => "The channel".into(),
                    };
                    problem(
                        "Busy channel",
                        format!("{place} is in use {percent:.0} % of the time, reported by {who}."),
                        "Prefer a quieter channel for your own access points.".into(),
                    )
                }
            },
            Self::OldRates => match row.has_80211b_rates {
                None => Verdict::NotReported,
                Some(false) => Verdict::Fine,
                Some(true) => problem(
                    "Old data rates enabled",
                    format!("{who} still allows 802.11b rates."),
                    "Turn them off if no old device needs them. Slow frames cost all others time."
                        .into(),
                ),
            },
        }
    }
}

/// The name, or the address if there is none.
fn who(row: &Row) -> String {
    if row.has_name() {
        row.name()
    } else {
        row.bssid.to_string()
    }
}

impl Situation<'_> {
    /// All problems, the most urgent first. Within a rule, the user's own
    /// networks come first, then by name. The signal has no influence, because
    /// it changes all the time and nobody could read on.
    pub fn insights(&self) -> Vec<Insight> {
        let mut rows: Vec<_> = self.present().collect();
        rows.sort_by_cached_key(|row| (!row.is_own, normalize(&who(row)), row.bssid));
        let mut found: Vec<_> = rows
            .into_iter()
            .flat_map(|row| {
                InsightRule::ALL.into_iter().filter_map(|rule| {
                    match rule.check(row, self.thresholds) {
                        Verdict::Problem(insight) => Some(insight),
                        _ => None,
                    }
                })
            })
            .collect();
        // Stable, so the order of the networks stays.
        found.sort_by_key(|insight| (Reverse(insight.severity), insight.rule));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        State,
        row::tests::{from_elements, row},
    };
    use std::collections::BTreeMap;
    use wavewalk_ie::{Channel, Width};

    /// In 2.4 GHz.
    fn at_channel(number: u8, width: Width) -> Row {
        let primary_mhz = Band::Ghz2.frequency(number);
        Row {
            primary_mhz: Some(primary_mhz),
            channel: Some(Channel {
                primary_mhz,
                width,
                center_mhz: primary_mhz,
                second_center_mhz: None,
                disabled_subchannels: 0,
            }),
            ..row(1, "Home", -50)
        }
    }

    fn check(rule: InsightRule, row: &Row) -> Verdict {
        rule.check(row, &Thresholds::default())
    }

    fn problem(rule: InsightRule, row: &Row) -> Insight {
        match check(rule, row) {
            Verdict::Problem(insight) => {
                assert_eq!((insight.rule, insight.bssid), (rule, row.bssid));
                assert!(!insight.advice.is_empty());
                insight
            }
            other => panic!("{rule:?} {other:?}"),
        }
    }

    #[test]
    fn security() {
        let with = |label: &str, class, has_tkip| Row {
            security: label.into(),
            security_class: class,
            has_tkip,
            ..row(1, "Home", -50)
        };
        let old = SecurityClass::OpenOrOutdated;
        let rule = InsightRule::Security;
        let open = problem(rule, &with("Open", old, false));
        assert_eq!(open.severity, Severity::High);
        assert_eq!(open.title, "Open network");
        assert_eq!(open.evidence, "Home has no encryption.");
        let wep = problem(rule, &with("WEP", old, false));
        assert_eq!(wep.title, "Outdated encryption");
        let tkip = problem(rule, &with("WPA2 Personal", old, true));
        assert_eq!(tkip.evidence, "Home uses WPA2 Personal with TKIP.");
        for class in [
            SecurityClass::Wpa3,
            SecurityClass::Wpa2Only,
            SecurityClass::EnhancedOpen,
        ] {
            assert_eq!(check(rule, &with("x", class, false)), Verdict::Fine);
        }
        // Damaged or no elements at all.
        let unknown = with("Unknown", SecurityClass::Unknown, false);
        assert_eq!(check(rule, &unknown), Verdict::NotReported);
    }

    #[test]
    fn real_elements_trigger_the_security_rule() {
        // The capability field of this helper has the privacy bit set.
        let wep = from_elements(1, -50, b"\x00\x01x");
        assert_eq!(problem(InsightRule::Security, &wep).evidence, "x uses WEP.");
        let tkip = from_elements(
            1,
            -50,
            b"\x00\x01x\x30\x14\x01\x00\x00\x0f\xac\x02\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x02\x00\x00",
        );
        let insight = problem(InsightRule::Security, &tkip);
        assert_eq!(insight.evidence, "x uses WPA2 Personal with TKIP.");
    }

    #[test]
    fn low_snr() {
        let with = |snr_db| Row {
            snr_db,
            ..row(1, "Home", -50)
        };
        let rule = InsightRule::LowSnr;
        let low = problem(rule, &with(Some(19.9)));
        assert_eq!(low.evidence, "Home is only 19 dB above the noise.");
        assert_eq!(check(rule, &with(Some(20.0))), Verdict::Fine);
        assert_eq!(check(rule, &with(None)), Verdict::NotReported);
        let strict = Thresholds {
            low_snr_db: 30.0,
            ..Thresholds::default()
        };
        let verdict = rule.check(&with(Some(25.0)), &strict);
        assert!(matches!(verdict, Verdict::Problem(_)));
    }

    #[test]
    fn overlapping_channel() {
        let rule = InsightRule::OverlappingChannel;
        let four = problem(rule, &at_channel(4, Width::Mhz20));
        assert_eq!(
            four.evidence,
            "Home uses channel 4, which overlaps 1 and 6."
        );
        assert_eq!(four.advice, "Move it to channel 1, 6 or 11.");
        let eleven = at_channel(11, Width::Mhz20);
        assert_eq!(check(rule, &eleven), Verdict::Fine);
        assert_eq!(check(rule, &row(1, "5 GHz", -50)), Verdict::NotConcerned);
        let unknown = Row {
            primary_mhz: None,
            ..row(1, "Home", -50)
        };
        assert_eq!(check(rule, &unknown), Verdict::NotReported);

        let european = Thresholds {
            channels_2ghz: vec![1, 5, 9, 13],
            ..Thresholds::default()
        };
        let thirteen = at_channel(13, Width::Mhz20);
        assert_eq!(rule.check(&thirteen, &european), Verdict::Fine);
        assert!(matches!(
            rule.check(&eleven, &european),
            Verdict::Problem(_)
        ));
        let only_one = Thresholds {
            channels_2ghz: vec![1],
            ..Thresholds::default()
        };
        let Verdict::Problem(far) = rule.check(&eleven, &only_one) else {
            panic!()
        };
        assert!(far.evidence.ends_with("which is not one of 1."));
    }

    #[test]
    fn wide_channel() {
        let rule = InsightRule::WideChannel;
        let wide = problem(rule, &at_channel(6, Width::Mhz40));
        assert_eq!(wide.evidence, "Home uses 40 MHz around channel 6.");
        let narrow = at_channel(6, Width::Mhz20);
        assert_eq!(check(rule, &narrow), Verdict::Fine);
        assert_eq!(check(rule, &row(1, "5 GHz", -50)), Verdict::NotConcerned);
        let unknown = Row {
            channel: None,
            ..narrow
        };
        assert_eq!(check(rule, &unknown), Verdict::NotReported);
    }

    #[test]
    fn high_use() {
        let with = |utilization| Row {
            utilization,
            ..row(1, "Home", -50)
        };
        let rule = InsightRule::HighUse;
        let busy = problem(rule, &with(Some(160)));
        assert_eq!(
            busy.evidence,
            "Channel 36 is in use 63 % of the time, reported by Home."
        );
        // What is shown as 50 % counts as 50 %.
        problem(rule, &with(Some(127)));
        assert_eq!(check(rule, &with(Some(120))), Verdict::Fine);
        assert_eq!(check(rule, &with(Some(0))), Verdict::Fine);
        assert_eq!(check(rule, &with(None)), Verdict::NotReported);
    }

    #[test]
    fn old_rates() {
        let with = |has_80211b_rates| Row {
            has_80211b_rates,
            ..row(1, "Home", -50)
        };
        let rule = InsightRule::OldRates;
        assert_eq!(problem(rule, &with(Some(true))).severity, Severity::Low);
        assert_eq!(check(rule, &with(Some(false))), Verdict::Fine);
        assert_eq!(check(rule, &with(None)), Verdict::NotReported);
    }

    #[test]
    fn order_and_stale_networks() {
        let mut weak = at_channel(4, Width::Mhz40);
        weak.has_80211b_rates = Some(true);
        let mut other = at_channel(3, Width::Mhz20);
        other.bssid = Bssid([2; 6]);
        other.ssid = wavewalk_ie::Ssid::new(b"attic");
        let mut own = at_channel(9, Width::Mhz20);
        own.bssid = Bssid([5; 6]);
        own.ssid = wavewalk_ie::Ssid::new(b"Zoo");
        own.is_own = true;
        let mut open = row(3, "", -80);
        open.security = "Open".into();
        open.security_class = SecurityClass::OpenOrOutdated;
        let gone = Row {
            state: State::Stale,
            bssid: Bssid([4; 6]),
            ..open.clone()
        };
        let rows = [weak.clone(), other.clone(), open.clone(), gone, own.clone()];
        let situation = Situation {
            rows: &rows,
            measured: &BTreeMap::new(),
            rules: None,
            is_scanned: true,
            thresholds: &Thresholds::default(),
            offset_db: 0.0,
        };
        let found = situation.insights();
        let order: Vec<_> = found.iter().map(|i| (i.rule, i.bssid)).collect();
        use InsightRule::*;
        assert_eq!(
            order,
            [
                (Security, open.bssid),
                (OverlappingChannel, own.bssid),
                (OverlappingChannel, other.bssid),
                (OverlappingChannel, weak.bssid),
                (WideChannel, weak.bssid),
                (OldRates, weak.bssid),
            ]
        );
        assert!(found[0].evidence.starts_with("02:00:5e:00:ab:03 has"));
    }
}
