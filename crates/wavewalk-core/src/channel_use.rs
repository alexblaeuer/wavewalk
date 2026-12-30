// SPDX-License-Identifier: GPL-3.0-or-later

//! What happens on each channel, and which one is the quietest.

use std::collections::BTreeMap;

use wavewalk_ie::{Band, channel_number};

use crate::{Bssid, Measured, Row, State, Thresholds, channels, occupied, thresholds::listed};

/// Half of a 20 MHz channel.
const HALF: u32 = 10;
/// Differences below these say nothing: both values move all the time.
const USE_STEP: f64 = 0.1;
const SIGNAL_STEP: f64 = 10.0;

/// What local rules say about a channel, as the adapter knows them. Its rule
/// not to start sending by itself is left out: that is about the adapter, and
/// some have it on every channel in 5 GHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelRule {
    pub frequency_mhz: u32,
    pub is_allowed: bool,
    /// The access point must listen for radar first, and leave when it hears
    /// any (DFS).
    pub has_radar: bool,
    pub is_indoor_only: bool,
}

/// Everything that the analysis looks at.
#[derive(Debug, Clone, Copy)]
pub struct Situation<'a> {
    pub rows: &'a [Row],
    /// By frequency.
    pub measured: &'a BTreeMap<u32, Measured>,
    /// `None` if they are not known, as for files.
    pub rules: Option<&'a [ChannelRule]>,
    /// At least one scan has ended well.
    pub is_scanned: bool,
    pub thresholds: &'a Thresholds,
    /// Of the antenna. Only for signal values in texts.
    pub offset_db: f64,
}

/// A network on a channel, or on a part of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Occupant {
    pub bssid: Bssid,
    pub name: String,
    pub dbm: Option<f64>,
    /// Its primary channel is this one. Otherwise, it only overlaps.
    pub is_primary: bool,
    pub is_own: bool,
    utilization: Option<u8>,
    stations: Option<u16>,
    beacon_airtime: Option<f64>,
}

/// The highest value that an access point on the channel reports.
#[derive(Debug, Clone, PartialEq)]
pub struct Reported {
    /// From 0 to 1.
    pub share: f64,
    pub by: String,
    /// Connected to that access point.
    pub stations: Option<u16>,
}

/// The estimated time for the beacons of all networks on the channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beacons {
    /// From 0 to 1.
    pub share: f64,
    /// So many networks do not tell enough to estimate theirs.
    pub missing: usize,
}

/// One channel of 20 MHz.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelUse {
    pub band: Band,
    pub number: u32,
    pub frequency_mhz: u32,
    /// `None` if the rules are not known.
    pub rule: Option<ChannelRule>,
    /// Strongest first.
    pub occupants: Vec<Occupant>,
    pub measured: Option<Measured>,
}

impl ChannelUse {
    /// Networks that have their primary channel here.
    pub fn on_it(&self) -> usize {
        self.occupants.iter().filter(|o| o.is_primary).count()
    }

    /// Networks on other channels that reach into this one.
    pub fn overlapping(&self) -> usize {
        self.occupants.len() - self.on_it()
    }

    pub fn strongest(&self) -> Option<&Occupant> {
        self.occupants.iter().find(|o| o.dbm.is_some())
    }

    pub fn reported(&self) -> Option<Reported> {
        self.reported_by(|_| true)
    }

    /// Access points report the use of their primary channel.
    fn reported_by(&self, counts: impl Fn(&Occupant) -> bool) -> Option<Reported> {
        self.occupants
            .iter()
            .filter(|o| o.is_primary && counts(o))
            .filter_map(|o| Some((o, o.utilization?)))
            .max_by_key(|(_, utilization)| *utilization)
            .map(|(o, utilization)| Reported {
                share: f64::from(utilization) / 255.0,
                by: o.name.clone(),
                stations: o.stations,
            })
    }

    /// `None` if no network on this channel tells enough.
    pub fn beacons(&self) -> Option<Beacons> {
        let on_it = self.occupants.iter().filter(|o| o.is_primary);
        let known: Vec<f64> = on_it.filter_map(|o| o.beacon_airtime).collect();
        (!known.is_empty()).then(|| Beacons {
            share: known.iter().sum(),
            missing: self.on_it() - known.len(),
        })
    }

    pub fn is_allowed(&self) -> Option<bool> {
        self.rule.map(|rule| rule.is_allowed)
    }

    pub fn has_radar(&self) -> bool {
        self.rule.is_some_and(|rule| rule.has_radar)
    }

    /// Clients look for access points on these channels first (6 GHz only).
    pub fn is_preferred_scanning(&self) -> bool {
        self.band == Band::Ghz6 && self.number % 16 == 5
    }

    fn range(&self) -> (u32, u32) {
        (self.frequency_mhz - HALF, self.frequency_mhz + HALF)
    }

    /// The use for the ranking, without the user's own networks.
    fn foreign_use(&self) -> Option<f64> {
        // What the adapter measures includes the user's own traffic.
        let has_own = self.occupants.iter().any(|o| o.is_own);
        let measured = self.measured.filter(|_| !has_own).map(|m| m.share);
        measured.or_else(|| Some(self.reported_by(|o| !o.is_own)?.share))
    }

    fn foreign(&self) -> impl Iterator<Item = &Occupant> {
        self.occupants.iter().filter(|o| !o.is_own)
    }
}

/// How quiet a channel is, apart from the user's own networks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quietness {
    /// Measured or reported.
    pub share: Option<f64>,
    pub others: usize,
    pub strongest_dbm: Option<f64>,
}

impl Quietness {
    pub(crate) fn new(channel: &ChannelUse) -> Self {
        let dbm = channel.foreign().filter_map(|o| o.dbm);
        Self {
            share: channel.foreign_use(),
            others: channel.foreign().count(),
            strongest_dbm: dbm.max_by(f64::total_cmp),
        }
    }

    /// Quieter by more than the values usually move.
    pub fn is_clearly_better_than(&self, other: &Self) -> bool {
        if let (Some(a), Some(b)) = (self.share, other.share)
            && (a - b).abs() >= USE_STEP
        {
            return a < b;
        }
        if self.others != other.others {
            return self.others < other.others;
        }
        match (self.strongest_dbm, other.strongest_dbm) {
            (Some(a), Some(b)) => a + SIGNAL_STEP <= b,
            _ => false,
        }
    }

    /// For example `3 other networks, the strongest at −60 dBm`. The antenna
    /// offset is for display only.
    pub fn describe(&self, offset_db: f64) -> String {
        let count = match self.others {
            0 => return "No other network is heard here".into(),
            1 => "1 other network".to_owned(),
            n => format!("{n} other networks"),
        };
        match self.strongest_dbm {
            None => count,
            Some(dbm) => {
                let dbm = format!("{:.0}", dbm + offset_db).replace('-', "−");
                let which = if self.others == 1 {
                    ""
                } else {
                    "the strongest "
                };
                format!("{count}, {which}at {dbm} dBm")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub band: Band,
    pub number: u32,
    pub frequency_mhz: u32,
    pub quietness: Quietness,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoSuggestion {
    /// There is no adapter that knows the local rules.
    RulesUnknown,
    /// No channel of the band may be used here.
    NotAllowed,
    NotScanned,
    /// Nothing was heard in the band, so it may just be deaf there.
    NothingHeard,
}

impl NoSuggestion {
    pub fn reason(self, band: Band) -> String {
        match self {
            Self::RulesUnknown => {
                "The channels that are allowed are not known without a live adapter.".into()
            }
            Self::NotAllowed => {
                format!("The adapter knows no channel in {band} that may be used here.")
            }
            Self::NotScanned => "No scan has finished yet.".into(),
            Self::NothingHeard => {
                format!("Nothing was heard in {band}, so there is too little data.")
            }
        }
    }
}

impl Situation<'_> {
    /// One entry per channel, from low to high. Channels that are not allowed
    /// are left out unless something is there.
    pub fn channel_table(&self, band: Band) -> Vec<ChannelUse> {
        let mut table: Vec<_> = channels(band)
            .map(|(number, mhz)| self.channel(band, number.into(), mhz))
            .collect();
        let used = self.present().filter(|row| row.band() == Some(band));
        for row in used {
            // Some lie between the usual ones.
            if let (Some(mhz), Some(number)) = (row.primary_mhz, row.channel_number())
                && table.iter().all(|c| c.frequency_mhz != mhz)
            {
                table.push(self.channel(band, number, mhz));
            }
        }
        for row in self.present().filter(|row| row.band() == Some(band)) {
            let ranges = match &row.channel {
                Some(channel) => occupied(channel),
                None => Vec::new(),
            };
            for channel in &mut table {
                let is_primary = row.primary_mhz == Some(channel.frequency_mhz);
                let (low, high) = channel.range();
                let is_in = ranges.iter().any(|(from, to)| *from < high && low < *to);
                if is_primary || is_in {
                    channel.occupants.push(Occupant::new(row, is_primary));
                }
            }
        }
        table.retain(|c| c.is_allowed() != Some(false) || !c.occupants.is_empty());
        for channel in &mut table {
            channel.occupants.sort_by(|a, b| {
                let key = |o: &Occupant| o.dbm.unwrap_or(f64::NEG_INFINITY);
                key(b).total_cmp(&key(a)).then(a.bssid.cmp(&b.bssid))
            });
        }
        table.sort_by_key(|c| c.frequency_mhz);
        table
    }

    /// Networks that were heard lately.
    pub(crate) fn present(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|row| row.state == State::Active)
    }

    fn channel(&self, band: Band, number: u32, mhz: u32) -> ChannelUse {
        ChannelUse {
            band,
            number,
            frequency_mhz: mhz,
            // A channel that the adapter does not know is not allowed.
            rule: self.rules.map(|rules| {
                let known = rules.iter().find(|r| r.frequency_mhz == mhz).copied();
                known.unwrap_or(ChannelRule {
                    frequency_mhz: mhz,
                    is_allowed: false,
                    has_radar: false,
                    is_indoor_only: false,
                })
            }),
            occupants: Vec::new(),
            measured: self.measured.get(&mhz).copied(),
        }
    }

    /// The quietest channel of a band.
    pub fn quietest(&self, band: Band) -> Result<Suggestion, NoSuggestion> {
        self.quietest_in(&self.channel_table(band), band, &[])
    }

    /// `table` must come from [`Self::channel_table`]. Channels in `avoid`,
    /// as ranges in MHz, are suggested only if there is no other.
    pub(crate) fn quietest_in(
        &self,
        table: &[ChannelUse],
        band: Band,
        avoid: &[(u32, u32)],
    ) -> Result<Suggestion, NoSuggestion> {
        if self.rules.is_none() {
            return Err(NoSuggestion::RulesUnknown);
        }
        let is_usual = |c: &&ChannelUse| {
            band != Band::Ghz2
                || u8::try_from(c.number).is_ok_and(|n| self.thresholds.channels_2ghz.contains(&n))
        };
        let mut candidates: Vec<_> = table
            .iter()
            .filter(|c| c.band == band && c.is_allowed() == Some(true))
            .filter(is_usual)
            .collect();
        if candidates.iter().any(|c| c.is_preferred_scanning()) {
            candidates.retain(|c| c.is_preferred_scanning());
        }
        if candidates.is_empty() {
            return Err(NoSuggestion::NotAllowed);
        }
        if !self.is_scanned {
            return Err(NoSuggestion::NotScanned);
        }
        if table
            .iter()
            .all(|c| c.occupants.is_empty() && c.measured.is_none())
        {
            return Err(NoSuggestion::NothingHeard);
        }
        let is_free = |c: &&&ChannelUse| {
            let (low, high) = c.range();
            avoid.iter().all(|(from, to)| high <= *from || *to <= low)
        };
        let free: Vec<_> = candidates.iter().filter(is_free).copied().collect();
        if !free.is_empty() {
            candidates = free;
        }

        // Use can be compared only if each channel with networks tells it.
        let has_all_uses = candidates
            .iter()
            .all(|c| c.foreign_use().is_some() || c.foreign().next().is_none());
        let limit = self.thresholds.high_use_percent / 100.0;
        let best = candidates.iter().min_by_key(|c| {
            let quiet = Quietness::new(c);
            let block = Block::new(c, table);
            (
                (
                    quiet.share.is_some_and(|share| share >= limit),
                    has_all_uses.then_some(steps(quiet.share.unwrap_or(0.0), USE_STEP / 2.0)),
                    quiet.others,
                    level(quiet.strongest_dbm),
                ),
                // Only for channels that are equal so far.
                !block.is_complete,
                block.others,
                level(block.strongest_dbm),
                c.has_radar(),
                c.frequency_mhz,
            )
        });
        let Some(best) = best else {
            return Err(NoSuggestion::NotAllowed);
        };
        Ok(self.suggestion(best, has_all_uses))
    }

    fn suggestion(&self, best: &ChannelUse, has_all_uses: bool) -> Suggestion {
        let quietness = Quietness::new(best);
        let percent = |share: f64| format!("{:.0} %", share * 100.0);
        let mut reasons = Vec::new();
        let has_own = best.occupants.iter().any(|o| o.is_own);
        if let Some(measured) = best.measured.filter(|_| !has_own) {
            reasons.push(format!(
                "In use {} of the time, measured by the adapter.",
                percent(measured.share)
            ));
        } else if let Some(reported) = best.reported_by(|o| !o.is_own) {
            reasons.push(format!(
                "In use {} of the time, reported by {}.",
                percent(reported.share),
                reported.by
            ));
        }
        if !has_all_uses {
            reasons.push(
                "Compared by the number and strength of networks, because not every channel \
                 with networks tells how busy it is."
                    .into(),
            );
        }
        if best.has_radar() {
            reasons.push(
                "Radar channel: the access point has to listen for radar first, and to leave \
                 when it hears any."
                    .into(),
            );
        }
        if best.rule.is_some_and(|rule| rule.is_indoor_only) {
            reasons.push("Allowed indoors only.".into());
        }
        if best.is_preferred_scanning() {
            reasons.push("Clients look for access points on this channel first (PSC).".into());
        }
        if best.band == Band::Ghz2 {
            reasons.push(format!(
                "Only channels {} are compared.",
                listed(&self.thresholds.channels_2ghz)
            ));
        }
        if self
            .present()
            .any(|r| r.is_own && r.band() == Some(best.band))
        {
            reasons.push("Your own networks are not counted.".into());
        }
        Suggestion {
            band: best.band,
            number: best.number,
            frequency_mhz: best.frequency_mhz,
            quietness,
            reasons,
        }
    }
}

impl Occupant {
    fn new(row: &Row, is_primary: bool) -> Self {
        Self {
            bssid: row.bssid,
            name: if row.has_name() {
                row.name()
            } else {
                row.bssid.to_string()
            },
            dbm: row.dbm(),
            is_primary,
            is_own: row.is_own,
            utilization: row.utilization,
            stations: row.stations,
            beacon_airtime: row.beacon_airtime,
        }
    }
}

/// The 80 MHz around a channel in 5 and 6 GHz, which wide networks take.
struct Block {
    /// All of its channels are allowed.
    is_complete: bool,
    others: usize,
    strongest_dbm: Option<f64>,
}

impl Block {
    fn new(channel: &ChannelUse, table: &[ChannelUse]) -> Self {
        let Some(first) = block_start(channel.band, channel.number) else {
            return Self {
                is_complete: true,
                others: 0,
                strongest_dbm: None,
            };
        };
        let parts: Vec<_> = table
            .iter()
            .filter(|c| (first..first + 16).contains(&c.number) && c.is_allowed() == Some(true))
            .collect();
        let mut others: Vec<_> = parts.iter().flat_map(|c| c.foreign()).collect();
        others.sort_by_key(|o| o.bssid);
        others.dedup_by_key(|o| o.bssid);
        Self {
            is_complete: parts.len() == 4,
            strongest_dbm: others.iter().filter_map(|o| o.dbm).max_by(f64::total_cmp),
            others: others.len(),
        }
    }
}

fn block_start(band: Band, number: u32) -> Option<u32> {
    let base = match (band, number) {
        (Band::Ghz2, _) => return None,
        (Band::Ghz5, ..100) => 36,
        (Band::Ghz5, 100..149) => 100,
        (Band::Ghz5, _) => 149,
        (Band::Ghz6, _) => 1,
    };
    let offset = number.checked_sub(base)?;
    Some(base + offset / 16 * 16)
}

/// Whole steps, so that a small change does not change the suggestion.
fn steps(value: f64, step: f64) -> i64 {
    whole(value / step)
}

fn level(dbm: Option<f64>) -> Option<i64> {
    dbm.map(|dbm| whole(dbm / (SIGNAL_STEP / 2.0)))
}

fn whole(value: f64) -> i64 {
    // Signals and shares are small numbers.
    value.round().clamp(-1e6, 1e6) as i64
}

/// The channel number of a frequency, for texts.
pub(crate) fn number_of(mhz: u32) -> String {
    channel_number(mhz).map_or_else(|| format!("{mhz} MHz"), |n| n.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::row::tests::row;
    use std::time::SystemTime;
    use wavewalk_ie::{Channel, Width};

    /// Channels are given as numbers. The range starts at the lowest one.
    pub fn network(last_byte: u8, band: Band, lowest: u8, width: Width, dbm: i32) -> Row {
        let primary_mhz = band.frequency(lowest);
        Row {
            primary_mhz: Some(primary_mhz),
            channel: Some(Channel {
                primary_mhz,
                width,
                center_mhz: primary_mhz - 10 + u32::from(width.mhz()) / 2,
                second_center_mhz: None,
                disabled_subchannels: 0,
            }),
            ..row(last_byte, &format!("Net {last_byte}"), dbm)
        }
    }

    /// Radar from 52 to 144. Nothing above 5.7 GHz and no channel 14.
    pub fn rules() -> Vec<ChannelRule> {
        [Band::Ghz2, Band::Ghz5, Band::Ghz6]
            .into_iter()
            .flat_map(channels)
            .map(|(_, mhz)| ChannelRule {
                frequency_mhz: mhz,
                is_allowed: !matches!(mhz, 2484 | 5735..=5924 | 6426..),
                has_radar: matches!(mhz, 5250..=5730),
                is_indoor_only: matches!(mhz, 5170..=5330),
            })
            .collect()
    }

    pub struct Data {
        pub rows: Vec<Row>,
        pub measured: BTreeMap<u32, Measured>,
        pub rules: Option<Vec<ChannelRule>>,
        pub is_scanned: bool,
        pub thresholds: Thresholds,
    }

    impl Data {
        pub fn new(rows: Vec<Row>) -> Self {
            Self {
                rows,
                measured: BTreeMap::new(),
                rules: Some(rules()),
                is_scanned: true,
                thresholds: Thresholds::default(),
            }
        }

        pub fn situation(&self) -> Situation<'_> {
            Situation {
                rows: &self.rows,
                measured: &self.measured,
                rules: self.rules.as_deref(),
                is_scanned: self.is_scanned,
                thresholds: &self.thresholds,
                offset_db: 0.0,
            }
        }

        pub fn measure(&mut self, mhz: u32, share: f64) {
            let at = SystemTime::UNIX_EPOCH;
            self.measured.insert(mhz, Measured { share, at });
        }

        fn best(&self, band: Band) -> u32 {
            self.situation().quietest(band).unwrap().number
        }
    }

    fn with_use(mut row: Row, utilization: u8) -> Row {
        row.utilization = Some(utilization);
        row.stations = Some(3);
        row
    }

    use Band::{Ghz2, Ghz5, Ghz6};
    use Width::{Mhz20, Mhz40, Mhz80, Mhz160};

    #[test]
    fn who_is_on_a_channel_and_who_overlaps() {
        let mut stale = network(5, Ghz2, 1, Mhz20, -30);
        stale.state = State::Stale;
        let data = Data::new(vec![
            network(1, Ghz2, 1, Mhz20, -70),
            network(2, Ghz2, 4, Mhz20, -50),
            network(3, Ghz2, 6, Mhz20, -60),
            network(4, Ghz5, 36, Mhz80, -40),
            stale,
        ]);
        let table = data.situation().channel_table(Ghz2);
        let of = |number| {
            let c = table.iter().find(|c| c.number == number).unwrap();
            let strongest = c.strongest().and_then(|o| o.dbm);
            (c.on_it(), c.overlapping(), strongest)
        };
        assert_eq!(of(1), (1, 1, Some(-50.0)));
        assert_eq!(of(6), (1, 1, Some(-50.0)));
        assert_eq!(of(11), (0, 0, None));
        assert_eq!(table.len(), 13, "14 is not allowed");

        let table = data.situation().channel_table(Ghz5);
        let used: Vec<_> = table
            .iter()
            .filter(|c| !c.occupants.is_empty())
            .map(|c| (c.number, c.on_it(), c.overlapping()))
            .collect();
        assert_eq!(used, [(36, 1, 0), (40, 0, 1), (44, 0, 1), (48, 0, 1)]);
        assert!(!table[0].has_radar() && table[4].has_radar());
    }

    #[test]
    fn the_three_kinds_of_use_stay_apart() {
        let mut second = with_use(network(2, Ghz2, 1, Mhz20, -70), 153);
        second.beacon_airtime = Some(0.02);
        let mut data = Data::new(vec![
            with_use(network(1, Ghz2, 1, Mhz20, -50), 51),
            second,
            // Tells about channel 4, not about 1.
            with_use(network(3, Ghz2, 4, Mhz20, -50), 255),
        ]);
        data.measure(2412, 0.25);
        let table = data.situation().channel_table(Ghz2);
        let one = &table[0];
        let reported = one.reported().unwrap();
        assert_eq!((reported.share, reported.by.as_str()), (0.6, "Net 2"));
        assert_eq!(one.measured.map(|m| m.share), Some(0.25));
        let beacons = one.beacons().unwrap();
        assert_eq!((beacons.share, beacons.missing), (0.02, 1));
        // Nothing is known about channel 11. This must not look like 0.
        let eleven = &table[10];
        assert_eq!(eleven.reported(), None);
        assert_eq!(eleven.measured, None);
        assert_eq!(eleven.beacons(), None);
    }

    #[test]
    fn use_counts_more_than_the_number_of_networks() {
        let rows = vec![
            with_use(network(1, Ghz2, 1, Mhz20, -50), 200),
            with_use(network(2, Ghz2, 6, Mhz20, -50), 20),
            with_use(network(3, Ghz2, 6, Mhz20, -50), 25),
            with_use(network(4, Ghz2, 11, Mhz20, -50), 90),
        ];
        let mut data = Data::new(rows);
        assert_eq!(data.best(Ghz2), 6);
        let best = data.situation().quietest(Ghz2).unwrap();
        assert!(best.reasons[0].contains("10 % of the time, reported by Net 3"));
        // What the adapter measures is better than what others report.
        data.measure(2437, 0.9);
        assert_eq!(data.best(Ghz2), 11);
    }

    #[test]
    fn without_all_uses_the_networks_are_compared() {
        let mut data = Data::new(vec![
            network(1, Ghz2, 1, Mhz20, -50),
            network(2, Ghz2, 6, Mhz20, -50),
            network(3, Ghz2, 6, Mhz20, -60),
            network(4, Ghz2, 11, Mhz20, -80),
        ]);
        assert_eq!(data.best(Ghz2), 11, "as many as on 1, but weaker");
        // A channel that is known to be busy comes last.
        data.rows[3].utilization = Some(200);
        assert_eq!(data.best(Ghz2), 1);
        let reasons = data.situation().quietest(Ghz2).unwrap().reasons;
        assert!(reasons[0].starts_with("Compared by the number"));
        // An empty channel is better than all others.
        data.rows.pop();
        assert_eq!(data.best(Ghz2), 11);
    }

    #[test]
    fn small_changes_do_not_matter() {
        let quiet = |share, others, strongest_dbm| Quietness {
            share,
            others,
            strongest_dbm,
        };
        let better = |a: Quietness, b| a.is_clearly_better_than(&b);
        assert!(better(quiet(Some(0.1), 5, None), quiet(Some(0.3), 1, None)));
        assert!(!better(
            quiet(Some(0.3), 1, None),
            quiet(Some(0.1), 5, None)
        ));
        assert!(!better(
            quiet(Some(0.10), 2, None),
            quiet(Some(0.15), 2, None)
        ));
        assert!(better(
            quiet(None, 1, Some(-50.0)),
            quiet(None, 2, Some(-90.0))
        ));
        assert!(better(
            quiet(None, 1, Some(-80.0)),
            quiet(None, 1, Some(-60.0))
        ));
        assert!(!better(
            quiet(None, 1, Some(-65.0)),
            quiet(None, 1, Some(-60.0))
        ));
        assert!(!better(quiet(None, 1, None), quiet(None, 1, Some(-60.0))));
    }

    #[test]
    fn own_networks_do_not_count() {
        let mut own = with_use(network(1, Ghz2, 1, Mhz20, -30), 250);
        own.is_own = true;
        let mut data = Data::new(vec![
            own,
            network(2, Ghz2, 6, Mhz20, -80),
            network(3, Ghz2, 11, Mhz20, -80),
        ]);
        // This includes the own traffic.
        data.measure(2412, 0.9);
        let best = data.situation().quietest(Ghz2).unwrap();
        assert_eq!((best.number, best.quietness.others), (1, 0));
        assert!(best.reasons.iter().any(|r| r.contains("not counted")));
        assert!(best.reasons.iter().all(|r| !r.contains('%')));
    }

    #[test]
    fn ghz2_uses_only_the_usual_channels() {
        let rows = (0..3).map(|i| network(i, Ghz2, 1 + 5 * i, Mhz20, -50));
        let mut data = Data::new(rows.collect());
        assert!([1, 6, 11].contains(&data.best(Ghz2)));
        data.thresholds.channels_2ghz = vec![1, 5, 9, 13];
        assert_eq!(data.best(Ghz2), 1, "each overlaps one or two");
        data.rows.remove(0);
        assert_eq!(data.best(Ghz2), 1);
    }

    #[test]
    fn ghz5_prefers_a_quiet_block_without_radar() {
        let mut data = Data::new(vec![network(1, Ghz5, 100, Mhz80, -50)]);
        assert_eq!(data.best(Ghz5), 36);
        // One narrow network makes the whole block less useful.
        data.rows.push(network(2, Ghz5, 48, Mhz20, -50));
        let best = data.situation().quietest(Ghz5).unwrap();
        assert_eq!(best.number, 52);
        assert!(best.reasons.iter().any(|r| r.starts_with("Radar channel")));
        data.rows.push(network(3, Ghz5, 36, Mhz160, -50));
        assert_eq!(data.best(Ghz5), 116);
    }

    #[test]
    fn ghz6_prefers_scanning_channels() {
        let data = Data::new(vec![network(1, Ghz6, 1, Mhz80, -50)]);
        let best = data.situation().quietest(Ghz6).unwrap();
        assert_eq!(best.number, 21, "1 and 17 are none, and 5 is in use");
        assert!(best.reasons.iter().any(|r| r.contains("PSC")));
        // Without any of them, others will do.
        let mut data = data;
        data.rules = data.rules.map(|rules| {
            let is_other = |r: &ChannelRule| channel_number(r.frequency_mhz).unwrap() % 16 != 5;
            rules.into_iter().filter(is_other).collect()
        });
        assert_eq!(data.best(Ghz6), 17);
    }

    #[test]
    fn too_little_data_gives_no_suggestion() {
        let error = |data: &Data, band| data.situation().quietest(band).unwrap_err();
        let mut data = Data::new(vec![network(1, Ghz2, 1, Mhz20, -50)]);
        assert_eq!(error(&data, Ghz5), NoSuggestion::NothingHeard);
        data.measure(5180, 0.1);
        assert_eq!(data.best(Ghz5), 40, "a measurement is data, too");
        data.is_scanned = false;
        assert_eq!(error(&data, Ghz2), NoSuggestion::NotScanned);
        data.is_scanned = true;
        data.rules = Some(Vec::new());
        assert_eq!(error(&data, Ghz2), NoSuggestion::NotAllowed);
        data.rules = None;
        assert_eq!(error(&data, Ghz2), NoSuggestion::RulesUnknown);
        // The table is still there.
        let table = data.situation().channel_table(Ghz2);
        assert_eq!((table.len(), table[0].is_allowed()), (14, None));
    }

    /// Whatever else speaks for a channel: it must be allowed.
    #[test]
    fn channels_that_are_not_allowed_are_never_suggested() {
        let mut seed = 7u32;
        let mut random = |limit: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % limit
        };
        let mut suggested = 0;
        for round in 0..600 {
            let mut data = Data::new(Vec::new());
            for i in 0..random(12) {
                let i = i as u8;
                let mut row = match random(3) {
                    0 => network(i, Ghz2, 1 + random(13) as u8, Mhz20, -60),
                    1 => network(i, Ghz5, 36 + 16 * random(2) as u8, Mhz80, -60),
                    _ => network(i, Ghz6, 1 + 8 * random(20) as u8, Mhz40, -60),
                };
                row.is_own = random(4) == 0;
                row.utilization = (random(2) == 0).then(|| random(256) as u8);
                data.rows.push(row);
            }
            // From hardly any to nearly all channels, and some rules missing.
            let share = 1 + round % 10;
            let mut rules = rules();
            rules.retain(|_| random(12) > 0);
            for rule in &mut rules {
                rule.is_allowed = random(10) < share;
                if random(5) == 0 {
                    data.measure(rule.frequency_mhz, f64::from(random(100)) / 100.0);
                }
            }
            data.rules = Some(rules.clone());
            let own: Vec<_> = data.rows.iter().filter(|r| r.is_own).cloned().collect();
            for band in [Ghz2, Ghz5, Ghz6] {
                let situation = data.situation();
                let table = situation.channel_table(band);
                let avoid: Vec<_> = own
                    .iter()
                    .filter_map(|r| r.channel.as_ref())
                    .flat_map(occupied)
                    .collect();
                for avoid in [&[][..], &avoid] {
                    let Ok(best) = situation.quietest_in(&table, band, avoid) else {
                        continue;
                    };
                    suggested += 1;
                    let rule = rules.iter().find(|r| r.frequency_mhz == best.frequency_mhz);
                    assert!(rule.is_some_and(|r| r.is_allowed), "{best:?}");
                    assert_eq!(best.band, band);
                }
            }
        }
        assert!(suggested > 500, "{suggested}");
    }

    #[test]
    fn descriptions() {
        let quiet = |others, strongest_dbm| Quietness {
            share: None,
            others,
            strongest_dbm,
        };
        assert_eq!(
            quiet(0, None).describe(0.0),
            "No other network is heard here"
        );
        assert_eq!(
            quiet(1, Some(-60.0)).describe(3.0),
            "1 other network, at −57 dBm"
        );
        assert_eq!(
            quiet(2, Some(-60.0)).describe(0.0),
            "2 other networks, the strongest at −60 dBm"
        );
        assert_eq!(quiet(2, None).describe(0.0), "2 other networks");
    }
}
