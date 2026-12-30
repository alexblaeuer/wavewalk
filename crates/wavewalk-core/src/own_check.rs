// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks the networks that the user has marked as their own.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wavewalk_ie::{Band, Ssid};

use crate::{
    AccessPoints, Bssid, Grouping, InsightRule, Row, SecurityClass, Situation, State,
    channel_use::{ChannelUse, Quietness, number_of},
    insight::Verdict,
    occupied,
    thresholds::listed,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Outcome {
    NeedsFixing,
    CouldBeFaster,
    WorksWell,
    /// A value that the check needs is missing.
    CouldNotCheck,
}

impl Outcome {
    pub const ALL: [Self; 4] = [
        Self::NeedsFixing,
        Self::CouldBeFaster,
        Self::WorksWell,
        Self::CouldNotCheck,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::NeedsFixing => "Needs Fixing",
            Self::CouldBeFaster => "Could Be Faster",
            Self::WorksWell => "Works Well",
            Self::CouldNotCheck => "Could Not Check",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Check {
    Rule(InsightRule),
    /// All radios with one name have the same security.
    SameSecurity,
    /// Own access points stay out of each other's way.
    SharedChannel,
    QuieterChannel,
    NarrowChannel,
    /// Radios that were not heard lately cannot be checked at all.
    Heard,
}

/// The texts may hold names from strangers: never read them as markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub outcome: Outcome,
    pub check: Check,
    pub title: String,
    /// The radios concerned, named by their access point, band and channel.
    pub access_points: Vec<String>,
    /// May be empty.
    pub evidence: String,
    /// Empty if there is nothing to change.
    pub advice: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// A guess, see [`AccessPoints`].
    pub access_points: usize,
    pub radios: usize,
    /// Sorted by outcome.
    pub findings: Vec<Finding>,
}

/// A radio of the user, with the number of the device it is in.
#[derive(Clone, Copy)]
struct Radio<'a> {
    row: &'a Row,
    device: usize,
}

impl Radio<'_> {
    fn label(&self) -> String {
        let name = self.row.ap_name.clone();
        let name = name.unwrap_or_else(|| self.row.bssid.to_string());
        match (self.row.band(), self.row.channel_number()) {
            (Some(band), Some(channel)) => format!("{name} ({band}, channel {channel})"),
            (Some(band), None) => format!("{name} ({band})"),
            _ => name,
        }
    }

    /// What it occupies, or at least its primary channel.
    fn ranges(&self) -> Vec<(u32, u32)> {
        match (&self.row.channel, self.row.primary_mhz) {
            (Some(channel), _) => occupied(channel),
            (None, Some(mhz)) => vec![(mhz.saturating_sub(10), mhz + 10)],
            (None, None) => Vec::new(),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        let others = other.ranges();
        self.ranges()
            .iter()
            .any(|(a, b)| others.iter().any(|(c, d)| a < d && c < b))
    }
}

/// The channel tables are the same for all radios.
type Tables = BTreeMap<Band, Vec<ChannelUse>>;

/// Collects the results of one check.
struct Results<'a> {
    check: Check,
    fine: Vec<Radio<'a>>,
    /// By reason.
    unknown: BTreeMap<String, Vec<Radio<'a>>>,
}

impl<'a> Results<'a> {
    fn new(check: Check) -> Self {
        Self {
            check,
            fine: Vec::new(),
            unknown: BTreeMap::new(),
        }
    }

    fn missing(&mut self, reason: impl Into<String>, radio: Radio<'a>) {
        self.unknown.entry(reason.into()).or_default().push(radio);
    }

    fn finish(self, report: &mut Vec<Finding>) {
        if !self.fine.is_empty() {
            report.push(Finding {
                outcome: Outcome::WorksWell,
                check: self.check,
                title: self.check.when_fine().into(),
                access_points: labels(&self.fine),
                evidence: String::new(),
                advice: String::new(),
            });
        }
        for (reason, radios) in self.unknown {
            report.push(Finding {
                outcome: Outcome::CouldNotCheck,
                check: self.check,
                title: self.check.name().into(),
                access_points: labels(&radios),
                evidence: reason,
                advice: String::new(),
            });
        }
    }
}

fn labels(radios: &[Radio]) -> Vec<String> {
    radios.iter().map(Radio::label).collect()
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::Rule(InsightRule::Security) => "Encryption",
            Self::Rule(InsightRule::LowSnr) => "Signal quality",
            Self::Rule(InsightRule::OverlappingChannel) => "Channel in 2.4 GHz",
            Self::Rule(InsightRule::WideChannel) => "Width in 2.4 GHz",
            Self::Rule(InsightRule::HighUse) => "Channel use",
            Self::Rule(InsightRule::OldRates) => "Old data rates",
            Self::SameSecurity => "Same security everywhere",
            Self::SharedChannel => "Own access points on separate channels",
            Self::QuieterChannel => "Quieter channel",
            Self::NarrowChannel => "Channel width",
            Self::Heard => "Not heard lately",
        }
    }

    fn when_fine(self) -> &'static str {
        match self {
            Self::Rule(InsightRule::Security) => "Encryption is up to date",
            Self::Rule(InsightRule::LowSnr) => "Signal is well above the noise",
            Self::Rule(InsightRule::OverlappingChannel) => "Channel in 2.4 GHz fits",
            Self::Rule(InsightRule::WideChannel) => "Width in 2.4 GHz leaves room for others",
            Self::Rule(InsightRule::HighUse) => "Channel is not busy",
            Self::Rule(InsightRule::OldRates) => "Old data rates are off",
            Self::SameSecurity => "Security is the same everywhere",
            Self::SharedChannel => "Own access points use separate channels",
            Self::QuieterChannel => "No clearly quieter channel",
            Self::NarrowChannel => "Channel is wide enough",
            Self::Heard => "Heard",
        }
    }

    /// What a missing value means for the check.
    fn when_missing(self) -> &'static str {
        match self {
            Self::Rule(InsightRule::Security) | Self::SameSecurity => {
                "The security settings could not be read."
            }
            Self::Rule(InsightRule::LowSnr) => "Noise is not reported.",
            Self::Rule(InsightRule::HighUse) => "The access point does not report its channel use.",
            Self::Rule(InsightRule::OldRates) => "The data rates were not received.",
            Self::Rule(InsightRule::WideChannel) | Self::NarrowChannel => {
                "The channel width is not reported."
            }
            Self::Rule(InsightRule::OverlappingChannel)
            | Self::SharedChannel
            | Self::QuieterChannel => "The channel is not fully known.",
            Self::Heard => "The last scans did not find it. It may be off or out of range.",
        }
    }
}

/// Whether a problem costs safety and reliability, or only speed.
fn outcome_of(rule: InsightRule) -> Outcome {
    match rule {
        InsightRule::Security | InsightRule::OverlappingChannel => Outcome::NeedsFixing,
        InsightRule::LowSnr
        | InsightRule::WideChannel
        | InsightRule::HighUse
        | InsightRule::OldRates => Outcome::CouldBeFaster,
    }
}

impl Situation<'_> {
    /// Checks all rows that are marked as the user's own.
    pub fn check_own(&self) -> Report {
        let groups = Grouping::AccessPoint.groups(self.rows, &mut AccessPoints::default());
        let devices: HashMap<Bssid, usize> = groups
            .iter()
            .enumerate()
            .flat_map(|(device, group)| group.members.iter().map(move |bssid| (*bssid, device)))
            .collect();
        let mut own: Vec<_> = self
            .rows
            .iter()
            .filter(|row| row.is_own)
            .map(|row| Radio {
                row,
                device: devices.get(&row.bssid).copied().unwrap_or(usize::MAX),
            })
            .collect();
        own.sort_by_key(|r| (r.row.primary_mhz, r.row.bssid));
        let (heard, lost): (Vec<_>, Vec<_>) =
            own.iter().partition(|r| r.row.state == State::Active);

        let tables: Tables = heard
            .iter()
            .filter_map(|r: &Radio| r.row.band())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|band| (band, self.channel_table(band)))
            .collect();
        let mut findings = Vec::new();
        self.check_rules(&heard, &tables, &mut findings);
        same_security(&heard, &mut findings);
        self.shared_channels(&heard, &tables, &mut findings);
        self.quieter_channels(&heard, &tables, &mut findings);
        self.narrow_channels(&heard, &mut findings);
        let mut results = Results::new(Check::Heard);
        for radio in lost {
            results.missing(Check::Heard.when_missing(), radio);
        }
        results.finish(&mut findings);
        // Stable, so the checks stay in their order.
        findings.sort_by_key(|f| f.outcome);

        let used: BTreeSet<_> = own.iter().map(|r| r.device).collect();
        Report {
            access_points: used.len(),
            radios: own.len(),
            findings,
        }
    }

    fn check_rules(&self, own: &[Radio], tables: &Tables, findings: &mut Vec<Finding>) {
        for rule in InsightRule::ALL {
            let check = Check::Rule(rule);
            let mut results = Results::new(check);
            // Each network has its own security, all else belongs to a radio.
            let radios = match rule {
                InsightRule::Security => own.to_vec(),
                _ => distinct(own),
            };
            for radio in radios {
                match rule.check(radio.row, self.thresholds) {
                    Verdict::Fine => results.fine.push(radio),
                    Verdict::NotConcerned => {}
                    Verdict::NotReported => results.missing(check.when_missing(), radio),
                    Verdict::Problem(insight) => {
                        let mut advice = own_advice(rule).map_or(insight.advice, str::to_owned);
                        if rule == InsightRule::OverlappingChannel
                            && let Ok(best) = self.alternative(&radio, own, tables)
                            && is_free(best.frequency_mhz, &taken(&radio, own))
                        {
                            advice = format!("{advice} Channel {} is the quietest.", best.number);
                        }
                        findings.push(Finding {
                            outcome: outcome_of(rule),
                            check,
                            title: insight.title,
                            access_points: vec![radio.label()],
                            evidence: insight.evidence,
                            advice,
                        });
                    }
                }
            }
            results.finish(findings);
        }
    }

    /// The quietest channel for a radio, away from the user's other access
    /// points if possible.
    fn alternative(
        &self,
        radio: &Radio,
        own: &[Radio],
        tables: &Tables,
    ) -> Result<crate::Suggestion, crate::NoSuggestion> {
        let Some(band) = radio.row.band() else {
            return Err(crate::NoSuggestion::NothingHeard);
        };
        let table = tables.get(&band).map(Vec::as_slice).unwrap_or_default();
        self.quietest_in(table, band, &taken(radio, own))
    }

    fn shared_channels(&self, own: &[Radio], tables: &Tables, findings: &mut Vec<Finding>) {
        let check = Check::SharedChannel;
        let mut results = Results::new(check);
        for band in [Band::Ghz2, Band::Ghz5, Band::Ghz6] {
            let radios: Vec<_> = distinct(own)
                .into_iter()
                .filter(|r| r.row.band() == Some(band))
                .collect();
            if radios
                .iter()
                .all(|r| Some(r.device) == radios.first().map(|f| f.device))
            {
                // Nothing to compare with.
                continue;
            }
            let mut left = radios;
            while let Some(first) = left.pop() {
                // Follows the overlaps from one to the next.
                let mut cluster = vec![first];
                let mut next = 0;
                while let Some(current) = cluster.get(next).copied() {
                    let (near, far) = left
                        .into_iter()
                        .partition(|r| r.device != current.device && r.overlaps(&current));
                    left = far;
                    cluster.extend::<Vec<_>>(near);
                    next += 1;
                }
                cluster.sort_by_key(|r| (r.row.primary_mhz, r.row.bssid));
                if cluster.len() == 1 {
                    if first.row.channel.is_some() {
                        results.fine.push(first);
                    } else {
                        results.missing(check.when_missing(), first);
                    }
                    continue;
                }
                let channels: BTreeSet<_> =
                    cluster.iter().filter_map(|r| r.row.primary_mhz).collect();
                let channels: Vec<_> = channels.into_iter().map(number_of).collect();
                let evidence = match channels.as_slice() {
                    [only] => format!("They share channel {only} in {band}."),
                    several => {
                        format!("Channels {} overlap in {band}.", listed(several))
                    }
                };
                let last = cluster.last().copied().unwrap_or(first);
                let free = self
                    .alternative(&last, own, tables)
                    .ok()
                    .filter(|best| is_free(best.frequency_mhz, &taken(&last, own)));
                let advice = match free {
                    Some(best) => format!(
                        "Move one of them away, for example to channel {}.{}",
                        best.number,
                        radar_note(best.frequency_mhz, self)
                    ),
                    None => "Move one of them away, or use narrower channels.".into(),
                };
                findings.push(Finding {
                    outcome: Outcome::CouldBeFaster,
                    check,
                    title: "Your access points wait for each other".into(),
                    access_points: labels(&cluster),
                    evidence,
                    advice,
                });
            }
        }
        results.finish(findings);
    }

    fn quieter_channels(&self, own: &[Radio], tables: &Tables, findings: &mut Vec<Finding>) {
        let check = Check::QuieterChannel;
        let mut results = Results::new(check);
        for radio in distinct(own) {
            let (Some(band), Some(mhz)) = (radio.row.band(), radio.row.primary_mhz) else {
                results.missing(check.when_missing(), radio);
                continue;
            };
            let rule = InsightRule::OverlappingChannel;
            if matches!(rule.check(radio.row, self.thresholds), Verdict::Problem(_)) {
                // That finding names the quietest channel already.
                continue;
            }
            let best = match self.alternative(&radio, own, tables) {
                Ok(best) => best,
                Err(why) => {
                    results.missing(why.reason(band), radio);
                    continue;
                }
            };
            let table = tables.get(&band).into_iter().flatten();
            let Some(now) = table.into_iter().find(|c| c.frequency_mhz == mhz) else {
                results.missing(check.when_missing(), radio);
                continue;
            };
            let now = Quietness::new(now);
            // With many own access points, no channel may be left for this one.
            let is_taken = !is_free(best.frequency_mhz, &taken(&radio, own));
            if is_taken || !best.quietness.is_clearly_better_than(&now) {
                results.fine.push(radio);
                continue;
            }
            findings.push(Finding {
                outcome: Outcome::CouldBeFaster,
                check,
                title: "A quieter channel is available".into(),
                access_points: vec![radio.label()],
                evidence: format!(
                    "Channel {}: {}. Channel {}: {}.",
                    number_of(mhz),
                    now.describe(self.offset_db),
                    best.number,
                    best.quietness.describe(self.offset_db),
                ),
                advice: format!(
                    "Try channel {}.{}",
                    best.number,
                    radar_note(best.frequency_mhz, self)
                ),
            });
        }
        results.finish(findings);
    }

    fn narrow_channels(&self, own: &[Radio], findings: &mut Vec<Finding>) {
        let check = Check::NarrowChannel;
        let mut results = Results::new(check);
        for radio in distinct(own) {
            let limit = self.thresholds.narrow_below_mhz;
            match (radio.row.band(), &radio.row.channel) {
                (Some(Band::Ghz2), _) => {}
                (None, _) | (_, None) => results.missing(check.when_missing(), radio),
                (Some(_), Some(channel)) if channel.width.mhz() >= limit => {
                    results.fine.push(radio);
                }
                (Some(band), Some(channel)) => findings.push(Finding {
                    outcome: Outcome::CouldBeFaster,
                    check,
                    title: format!("Narrow channel in {band}"),
                    access_points: vec![radio.label()],
                    evidence: format!("It uses only {}.", channel.width),
                    advice: format!(
                        "Set it to {limit} MHz if there is room. With many access points close \
                         to each other, narrow channels can be right."
                    ),
                }),
            }
        }
        results.finish(findings);
    }
}

/// One entry per radio, even if it serves several networks.
fn distinct<'a>(own: &[Radio<'a>]) -> Vec<Radio<'a>> {
    let mut seen = BTreeSet::new();
    own.iter()
        .filter(|r| r.row.primary_mhz.is_none() || seen.insert((r.device, r.row.primary_mhz)))
        .copied()
        .collect()
}

/// What the user's other access points occupy.
fn taken(radio: &Radio, own: &[Radio]) -> Vec<(u32, u32)> {
    let others = own.iter().filter(|r| r.device != radio.device);
    others.flat_map(Radio::ranges).collect()
}

fn is_free(mhz: u32, taken: &[(u32, u32)]) -> bool {
    taken.iter().all(|(a, b)| mhz + 10 <= *a || *b + 10 <= mhz)
}

fn radar_note(mhz: u32, situation: &Situation) -> &'static str {
    let rules = situation.rules.unwrap_or_default();
    if rules.iter().any(|r| r.frequency_mhz == mhz && r.has_radar) {
        " The access point has to check for radar there."
    } else {
        ""
    }
}

/// The user can change their own network, so the advice is more direct.
fn own_advice(rule: InsightRule) -> Option<&'static str> {
    match rule {
        InsightRule::Security => {
            Some("Turn on WPA3, or WPA2/WPA3 if older devices need it, and turn off TKIP.")
        }
        InsightRule::HighUse => {
            Some("Look for a quieter channel, or use the 5 or 6 GHz band more.")
        }
        _ => None,
    }
}

fn same_security(own: &[Radio], findings: &mut Vec<Finding>) {
    let check = Check::SameSecurity;
    let mut results = Results::new(check);
    let mut networks: BTreeMap<Vec<u8>, Vec<Radio>> = BTreeMap::new();
    for radio in own {
        if let Some(Ssid::Name(name)) = &radio.row.ssid {
            networks.entry(name.clone()).or_default().push(*radio);
        }
    }
    for radios in networks.into_values() {
        if radios.len() < 2 {
            // Nothing to compare with.
            continue;
        }
        let (known, unknown): (Vec<_>, Vec<_>) = radios
            .into_iter()
            .partition(|r| r.row.security_class != SecurityClass::Unknown);
        for radio in unknown {
            results.missing(check.when_missing(), radio);
        }
        if known.len() < 2 {
            continue;
        }
        if !differs(&known) {
            results.fine.extend(known);
            continue;
        }
        let name = known.first().map(|r| r.row.name()).unwrap_or_default();
        let mut settings: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for radio in &known {
            let tkip = if radio.row.has_tkip { " with TKIP" } else { "" };
            let setting = format!("{}{tkip}", radio.row.security);
            settings.entry(setting).or_default().push(radio.label());
        }
        let evidence: Vec<_> = settings
            .into_iter()
            .map(|(setting, radios)| format!("{setting}: {}.", radios.join(", ")))
            .collect();
        let weakest = known.iter().map(|r| r.row.security_class).max();
        let weak: Vec<_> = known
            .iter()
            .filter(|r| Some(r.row.security_class) == weakest)
            .copied()
            .collect();
        findings.push(Finding {
            outcome: Outcome::NeedsFixing,
            check,
            title: format!("{name} has different security settings"),
            access_points: labels(&weak),
            evidence: evidence.join(" "),
            advice: "Use the same setting everywhere, the strongest one that all your devices \
                     support. Otherwise, devices may stay on the weaker one."
                .into(),
        });
    }
    results.finish(findings);
}

/// 6 GHz allows only WPA3, so next to WPA2/WPA3 on the other bands that is
/// not a difference.
fn differs(radios: &[Radio]) -> bool {
    let (six, older): (Vec<_>, Vec<_>) = radios
        .iter()
        .partition(|r| r.row.band() == Some(Band::Ghz6));
    let settings = |radios: &[&Radio]| -> BTreeSet<_> {
        let rows = radios.iter().map(|r| r.row);
        rows.map(|row| (row.security.clone(), row.has_tkip))
            .collect()
    };
    let classes = |radios: &[&Radio]| -> BTreeSet<_> {
        radios.iter().map(|r| r.row.security_class).collect()
    };
    settings(&six).len() > 1
        || settings(&older).len() > 1
        || !six.is_empty() && !older.is_empty() && classes(&six) != classes(&older)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel_use::tests::{Data, network};
    use Band::{Ghz2, Ghz5, Ghz6};
    use Outcome::*;
    use wavewalk_ie::Width::{self, Mhz20, Mhz40, Mhz80, Mhz160};

    /// An own radio without any problem. `device` keeps addresses apart, so
    /// that each is an access point of its own.
    fn own(device: u8, band: Band, channel: u8, width: Width) -> Row {
        let mut row = network(1, band, channel, width, -50);
        row.bssid = Bssid([2, 0, 0x5e, device, 0, 1]);
        row.ssid = Ssid::new(b"Home");
        row.is_own = true;
        row.ap_name = Some(format!("AP {device}"));
        row.security = "WPA3 Personal".into();
        row.security_class = SecurityClass::Wpa3;
        row.snr_db = Some(40.0);
        row.utilization = Some(20);
        row.has_80211b_rates = Some(false);
        row
    }

    /// Title or reason, and the access points, for one check.
    fn results(data: &Data, check: Check) -> Vec<(Outcome, usize)> {
        let report = data.situation().check_own();
        let findings = report.findings.iter().filter(|f| f.check == check);
        findings
            .map(|f| {
                assert!(!f.access_points.is_empty(), "each names an access point");
                assert!(!f.title.is_empty());
                let is_problem = matches!(f.outcome, NeedsFixing | CouldBeFaster);
                assert_eq!(!f.advice.is_empty(), is_problem, "{f:?}");
                assert_eq!(f.evidence.is_empty(), f.outcome == WorksWell, "{f:?}");
                (f.outcome, f.access_points.len())
            })
            .collect()
    }

    /// A problem, no problem, and missing data.
    fn three(check: Check, bad: Row, good: Row, missing: Row, outcome: Outcome) {
        let of = |row| results(&Data::new(vec![row]), check);
        assert_eq!(of(bad), [(outcome, 1)], "{check:?}");
        assert_eq!(of(good), [(WorksWell, 1)], "{check:?}");
        assert_eq!(of(missing), [(CouldNotCheck, 1)], "{check:?}");
    }

    #[test]
    fn rules_from_the_insights() {
        let good = own(1, Ghz2, 6, Mhz20);
        let mut open = good.clone();
        open.security = "Open".into();
        open.security_class = SecurityClass::OpenOrOutdated;
        let mut unknown = good.clone();
        unknown.security_class = SecurityClass::Unknown;
        let security = Check::Rule(InsightRule::Security);
        three(security, open, good.clone(), unknown, NeedsFixing);

        let snr = |snr_db| Row {
            snr_db,
            ..good.clone()
        };
        let check = Check::Rule(InsightRule::LowSnr);
        three(
            check,
            snr(Some(9.0)),
            good.clone(),
            snr(None),
            CouldBeFaster,
        );

        let mut lost = good.clone();
        lost.primary_mhz = None;
        let check = Check::Rule(InsightRule::OverlappingChannel);
        let four = own(1, Ghz2, 4, Mhz20);
        three(check, four, good.clone(), lost, NeedsFixing);

        let no_width = |row: &Row| Row {
            channel: None,
            ..row.clone()
        };
        let check = Check::Rule(InsightRule::WideChannel);
        let wide = own(1, Ghz2, 6, Mhz40);
        three(check, wide, good.clone(), no_width(&good), CouldBeFaster);

        let busy = |utilization| Row {
            utilization,
            ..good.clone()
        };
        let check = Check::Rule(InsightRule::HighUse);
        three(
            check,
            busy(Some(200)),
            good.clone(),
            busy(None),
            CouldBeFaster,
        );

        let rates = |has_80211b_rates| Row {
            has_80211b_rates,
            ..good.clone()
        };
        let check = Check::Rule(InsightRule::OldRates);
        three(
            check,
            rates(Some(true)),
            good.clone(),
            rates(None),
            CouldBeFaster,
        );

        let check = Check::NarrowChannel;
        let fine = own(1, Ghz5, 36, Mhz80);
        let narrow = own(1, Ghz5, 36, Mhz40);
        three(check, narrow, fine.clone(), no_width(&fine), CouldBeFaster);
        let good = Data::new(vec![good]);
        assert_eq!(results(&good, check), [], "2.4 GHz is not concerned");
    }

    #[test]
    fn same_security_everywhere() {
        let check = Check::SameSecurity;
        let with = |device, band, label: &str, class| Row {
            security: label.into(),
            security_class: class,
            ..own(device, band, 36, Mhz80)
        };
        let of = |rows| results(&Data::new(rows), check);
        let wpa3 = with(1, Ghz5, "WPA3 Personal", SecurityClass::Wpa3);
        let mixed = with(2, Ghz5, "WPA2/WPA3 Personal", SecurityClass::Wpa3);
        let wpa2 = with(3, Ghz5, "WPA2 Personal", SecurityClass::Wpa2Only);
        let unknown = with(4, Ghz5, "Unknown", SecurityClass::Unknown);
        let six = with(5, Ghz6, "WPA3 Personal", SecurityClass::Wpa3);

        assert_eq!(of(vec![mixed.clone(), wpa2.clone()]), [(NeedsFixing, 1)]);
        assert_eq!(of(vec![wpa3.clone(), mixed.clone()]), [(NeedsFixing, 2)]);
        assert_eq!(of(vec![wpa2.clone(), wpa2.clone()]), [(WorksWell, 2)]);
        assert_eq!(of(vec![wpa3.clone()]), [], "nothing to compare with");
        assert_eq!(of(vec![wpa3.clone(), unknown]), [(CouldNotCheck, 1)]);
        // 6 GHz allows only WPA3.
        assert_eq!(of(vec![mixed, six.clone()]), [(WorksWell, 2)]);
        assert_eq!(of(vec![wpa2.clone(), six]), [(NeedsFixing, 1)]);
        // Another name is another network.
        let mut guests = wpa2;
        guests.ssid = Ssid::new(b"Guests");
        assert_eq!(of(vec![wpa3, guests]), []);
    }

    #[test]
    fn the_weaker_access_point_is_named() {
        let mut office = own(2, Ghz5, 52, Mhz80);
        office.security = "WPA2 Personal".into();
        office.security_class = SecurityClass::Wpa2Only;
        let data = Data::new(vec![own(1, Ghz5, 36, Mhz80), office]);
        let report = data.situation().check_own();
        let finding = &report.findings[0];
        assert_eq!(finding.check, Check::SameSecurity);
        assert_eq!(finding.access_points, ["AP 2 (5 GHz, channel 52)"]);
        assert_eq!(
            finding.evidence,
            "WPA2 Personal: AP 2 (5 GHz, channel 52). WPA3 Personal: AP 1 (5 GHz, channel 36)."
        );
        assert_eq!((report.access_points, report.radios), (2, 2));
    }

    #[test]
    fn shared_channels() {
        let check = Check::SharedChannel;
        let of = |rows| results(&Data::new(rows), check);
        let a = own(1, Ghz5, 36, Mhz80);
        let b = own(2, Ghz5, 44, Mhz20);
        let apart = own(3, Ghz5, 100, Mhz80);
        assert_eq!(of(vec![a.clone(), b.clone()]), [(CouldBeFaster, 2)]);
        assert_eq!(of(vec![a.clone(), apart.clone()]), [(WorksWell, 2)]);
        assert_eq!(
            of(vec![a.clone(), b.clone(), apart.clone()]),
            [(CouldBeFaster, 2), (WorksWell, 1)]
        );
        assert_eq!(of(vec![a.clone()]), [], "nothing to compare with");
        // Two that do not meet, but both meet a third one.
        let wide = own(4, Ghz5, 36, Mhz160);
        let far = own(5, Ghz5, 60, Mhz20);
        assert_eq!(of(vec![b.clone(), far, wide]), [(CouldBeFaster, 3)]);
        // Without a width, only a sure overlap counts.
        let mut unknown = own(6, Ghz5, 52, Mhz20);
        unknown.channel = None;
        assert_eq!(
            of(vec![a.clone(), unknown]),
            [(WorksWell, 1), (CouldNotCheck, 1)]
        );
        // One device can serve two networks on the same radio.
        let mut guests = a.clone();
        guests.bssid.0[5] = 2;
        guests.ssid = Ssid::new(b"Guests");
        assert_eq!(of(vec![a.clone(), guests]), []);

        let data = Data::new(vec![a, b]);
        let report = data.situation().check_own();
        let finding = report.findings.iter().find(|f| f.check == check).unwrap();
        assert_eq!(finding.evidence, "Channels 36 and 44 overlap in 5 GHz.");
        assert!(
            finding.advice.contains("for example to channel 52."),
            "{}",
            finding.advice
        );
        assert!(finding.advice.contains("radar"));
    }

    #[test]
    fn quieter_channels() {
        let check = Check::QuieterChannel;
        let mut data = Data::new(vec![
            own(1, Ghz2, 1, Mhz20),
            network(2, Ghz2, 1, Mhz20, -50),
            network(3, Ghz2, 1, Mhz20, -50),
            network(4, Ghz2, 6, Mhz20, -50),
        ]);
        assert_eq!(results(&data, check), [(CouldBeFaster, 1)]);
        let report = data.situation().check_own();
        let finding = report.findings.iter().find(|f| f.check == check).unwrap();
        assert_eq!(finding.advice, "Try channel 11.");
        assert_eq!(
            finding.evidence,
            "Channel 1: 2 other networks, the strongest at −50 dBm. \
             Channel 11: No other network is heard here."
        );

        // The quiet channel belongs to another own access point already.
        data.rows.push(own(7, Ghz2, 11, Mhz20));
        let report = data.situation().check_own();
        let finding = report.findings.iter().find(|f| f.check == check).unwrap();
        assert_eq!(finding.advice, "Try channel 6.");
        data.rows.push(own(8, Ghz2, 6, Mhz20));
        assert_eq!(results(&data, check), [(WorksWell, 3)], "none is left");

        // Without the rules, nothing can be suggested.
        data.rules = None;
        assert_eq!(results(&data, check), [(CouldNotCheck, 3)]);
        // Without a channel, there is nothing to compare.
        let mut lost = own(1, Ghz2, 1, Mhz20);
        lost.primary_mhz = None;
        assert_eq!(results(&Data::new(vec![lost]), check), [(CouldNotCheck, 1)]);
    }

    #[test]
    fn an_overlapping_channel_is_reported_once() {
        let data = Data::new(vec![
            own(1, Ghz2, 4, Mhz20),
            network(2, Ghz2, 1, Mhz20, -50),
            network(3, Ghz2, 6, Mhz20, -50),
        ]);
        assert_eq!(results(&data, Check::QuieterChannel), []);
        let report = data.situation().check_own();
        assert_eq!(
            report.findings[0].advice,
            "Move it to channel 1, 6 or 11. Channel 11 is the quietest."
        );
    }

    #[test]
    fn radios_that_are_gone_are_not_called_good() {
        let mut gone = own(1, Ghz2, 1, Mhz20);
        gone.state = State::Stale;
        let data = Data::new(vec![gone, network(2, Ghz2, 1, Mhz20, -50)]);
        let report = data.situation().check_own();
        assert_eq!(report.radios, 1);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(results(&data, Check::Heard), [(CouldNotCheck, 1)]);
        // Nobody marked anything.
        let none = Data::new(vec![network(2, Ghz2, 1, Mhz20, -50)]);
        assert_eq!(none.situation().check_own(), Report::default());
        assert_eq!(results(&none, Check::Heard), []);
    }

    #[test]
    fn a_radio_with_two_networks_is_checked_once() {
        let home = own(1, Ghz2, 4, Mhz20);
        let mut guests = home.clone();
        guests.bssid.0[5] = 2;
        guests.ssid = Ssid::new(b"Guests");
        let data = Data::new(vec![home, guests]);
        let channel = Check::Rule(InsightRule::OverlappingChannel);
        assert_eq!(results(&data, channel).len(), 1);
        // But each network has its own encryption.
        let security = Check::Rule(InsightRule::Security);
        assert_eq!(results(&data, security), [(WorksWell, 2)]);
        let report = data.situation().check_own();
        assert_eq!((report.access_points, report.radios), (1, 2));
    }

    #[test]
    fn findings_are_sorted_by_outcome() {
        let mut row = own(1, Ghz2, 4, Mhz40);
        row.snr_db = None;
        let report = Data::new(vec![row]).situation().check_own();
        let outcomes: Vec<_> = report.findings.iter().map(|f| f.outcome).collect();
        assert!(outcomes.is_sorted());
        for outcome in Outcome::ALL {
            assert!(outcomes.contains(&outcome), "{outcome:?}");
        }
    }

    /// This runs on each scan, in the thread of the interface.
    #[test]
    fn a_campus_does_not_take_long() {
        let rows = (0..300u16).map(|i| {
            let device = (i / 3) as u8;
            let mut row = match i % 3 {
                0 => own(device, Ghz2, 1 + device % 11, Mhz20),
                1 => own(device, Ghz5, 36 + 16 * (device % 2), Mhz80),
                _ => own(device, Ghz6, 1 + 16 * (device % 5), Mhz80),
            };
            row.bssid.0[5] = (i % 3) as u8;
            row
        });
        let data = Data::new(rows.collect());
        let begin = std::time::Instant::now();
        let report = data.situation().check_own();
        assert_eq!(report.radios, 300);
        let time = begin.elapsed();
        // Without optimization, and maybe next to other tests.
        assert!(time.as_secs() < 2, "{time:?}");
    }
}
