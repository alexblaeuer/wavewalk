// SPDX-License-Identifier: GPL-3.0-or-later

//! Merges observations into a list of networks.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry},
    time::{Duration, SystemTime},
};

use wavewalk_ie::{Element, Ssid, Summary, decode};

use crate::{
    Bssid, ChannelSurvey, ElementsFrom, Measured, Observation, Signal, Snapshot,
    utilization::Meter, vendor::vendor,
};

/// The kernel tells how long ago a network was heard, so the same sighting
/// gets a slightly different time with each reading. Beacons are usually
/// 102 ms apart.
const SAME_SIGHTING: Duration = Duration::from_millis(50);

/// When to forget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub stale_after: Option<Duration>,
    pub remove_after: Option<Duration>,
    /// Signal values to keep per network. The oldest are dropped.
    pub history: usize,
}

impl Limits {
    pub fn live() -> Self {
        Self {
            stale_after: Some(Duration::from_secs(30)),
            remove_after: Some(Duration::from_secs(300)),
            // More than 8 hours with a scan every 8 seconds.
            history: 4096,
        }
    }

    /// Nothing gets old in a file.
    pub fn file() -> Self {
        Self {
            stale_after: None,
            remove_after: None,
            // About an hour if every beacon was captured.
            history: 36_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Active,
    /// Not heard for a while. Its values are the last known ones.
    Stale,
}

/// One point of the signal graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub at: SystemTime,
    pub signal: Option<Signal>,
    pub noise_dbm: Option<i8>,
}

/// One network on one radio, with its latest values.
#[derive(Debug, Clone, PartialEq)]
pub struct Network {
    pub bssid: Bssid,
    pub vendor: Option<&'static str>,
    pub state: State,
    pub first_seen: SystemTime,
    pub last_seen: SystemTime,
    pub associated: bool,
    pub frequency_mhz: Option<u32>,
    pub signal: Option<Signal>,
    pub noise_dbm: Option<i8>,
    pub beacon_interval_tu: Option<u16>,
    pub capability: Option<u16>,
    /// The decoded elements. Each keeps its raw bytes.
    pub elements: Vec<Element>,
    pub summary: Summary,
    /// Raw elements of the last beacon, if one was heard.
    pub beacon_elements: Option<Vec<u8>>,
    /// Oldest first.
    pub history: VecDeque<Sample>,
    raw: Vec<u8>,
    raw_from: ElementsFrom,
    learned_name: Option<Ssid>,
}

impl Network {
    /// The name. For a hidden network, the one it told in another frame, if
    /// any; [`Self::is_hidden`] still tells that it is hidden.
    pub fn ssid(&self) -> Option<&Ssid> {
        match &self.summary.ssid {
            Some(Ssid::Name(_)) => self.summary.ssid.as_ref(),
            hidden => self.learned_name.as_ref().or(hidden.as_ref()),
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.summary.ssid == Some(Ssid::Hidden)
    }

    /// Signal to noise. `None` unless both are reported in dBm.
    pub fn snr_db(&self) -> Option<f64> {
        Some(self.signal?.dbm()? - f64::from(self.noise_dbm?))
    }

    fn new(first: &Observation, at: SystemTime) -> Self {
        Self {
            bssid: first.bssid,
            vendor: vendor(first.bssid),
            state: State::Active,
            first_seen: at,
            last_seen: at,
            associated: false,
            frequency_mhz: None,
            signal: None,
            noise_dbm: None,
            beacon_interval_tu: None,
            capability: None,
            elements: Vec::new(),
            summary: Summary::new(&[], None, None),
            beacon_elements: None,
            history: VecDeque::new(),
            raw: Vec::new(),
            raw_from: ElementsFrom::Unknown,
            learned_name: None,
        }
    }

    /// Takes over what is new. The caller made sure it is not outdated.
    fn update(&mut self, new: Observation, at: SystemTime, noise_dbm: Option<i8>, limit: usize) {
        let is_new_sighting = self.history.is_empty() || at > self.last_seen + SAME_SIGHTING;
        if is_new_sighting {
            self.last_seen = at;
            self.history.push_back(Sample {
                at,
                signal: new.signal,
                noise_dbm,
            });
            while self.history.len() > limit {
                self.history.pop_front();
            }
        }
        self.signal = new.signal;
        self.noise_dbm = noise_dbm;
        self.associated = new.associated;
        self.beacon_interval_tu = new.beacon_interval_tu.or(self.beacon_interval_tu);

        // Answers to clients lack some elements, so do not let them replace
        // those of a beacon.
        let keep_old =
            self.raw_from == ElementsFrom::Beacon && new.elements_from != ElementsFrom::Beacon;
        if keep_old {
            self.learn_name(&new.elements);
            return;
        }
        if new.elements_from == ElementsFrom::Beacon {
            self.beacon_elements = Some(new.elements.clone());
        } else if new.beacon_elements.is_some() {
            self.beacon_elements = new.beacon_elements;
        }
        if self.raw != new.elements
            || self.frequency_mhz != new.frequency_mhz
            || self.capability != new.capability
        {
            if let Some(Ssid::Name(_)) = self.summary.ssid {
                self.learned_name = self.summary.ssid.take();
            }
            self.elements = decode(&new.elements);
            self.summary = Summary::new(&self.elements, new.frequency_mhz, new.capability);
        }
        self.frequency_mhz = new.frequency_mhz;
        self.capability = new.capability;
        self.raw = new.elements;
        self.raw_from = new.elements_from;
    }

    fn learn_name(&mut self, elements: &[u8]) {
        if !matches!(self.summary.ssid, Some(Ssid::Name(_)))
            && let Some(name @ Ssid::Name(_)) = Summary::new(&decode(elements), None, None).ssid
        {
            self.learned_name = Some(name);
        }
    }

    /// Repairs times that lie ahead because the clock was set back.
    fn clock_was_set_back(&mut self, now: SystemTime) {
        self.history.retain(|sample| sample.at <= now);
        self.last_seen = self.last_seen.min(now);
        self.first_seen = self.first_seen.min(now);
    }
}

/// Which networks an update touched, so that a view can change only those.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub added: BTreeSet<Bssid>,
    pub updated: BTreeSet<Bssid>,
    pub removed: BTreeSet<Bssid>,
}

/// All networks from one source, merged by BSSID.
#[derive(Debug, Clone)]
pub struct NetworkList {
    networks: BTreeMap<Bssid, Network>,
    limits: Limits,
    /// The latest channel statistics.
    surveys: Vec<ChannelSurvey>,
    meter: Meter,
    skipped: usize,
    updated_at: Option<SystemTime>,
}

impl NetworkList {
    pub fn new(limits: Limits) -> Self {
        Self {
            networks: BTreeMap::new(),
            limits,
            surveys: Vec::new(),
            meter: Meter::default(),
            skipped: 0,
            updated_at: None,
        }
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Network> {
        self.networks.values()
    }

    pub fn get(&self, bssid: Bssid) -> Option<&Network> {
        self.networks.get(&bssid)
    }

    pub fn len(&self) -> usize {
        self.networks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.networks.is_empty()
    }

    pub fn surveys(&self) -> &[ChannelSurvey] {
        &self.surveys
    }

    /// How busy the channels are, by frequency. Worked out from the change
    /// between two readings of the adapter.
    pub fn measured(&self) -> &BTreeMap<u32, Measured> {
        self.meter.measured()
    }

    /// Damaged entries in all updates so far.
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// Takes over the results of a scan, and forgets networks that were not
    /// heard for too long.
    pub fn update(&mut self, snapshot: Snapshot) -> Changes {
        self.merge(snapshot, self.limits.remove_after)
    }

    /// Takes over what is known although scanning failed. Networks can become
    /// stale, but none is removed: nobody listened for them.
    pub fn update_without_scan(&mut self, snapshot: Snapshot) -> Changes {
        self.merge(snapshot, None)
    }

    fn merge(&mut self, snapshot: Snapshot, remove_after: Option<Duration>) -> Changes {
        let now = snapshot.taken_at;
        let mut changes = Changes::default();
        if self.updated_at.is_some_and(|before| now < before) {
            for network in self.networks.values_mut() {
                network.clock_was_set_back(now);
            }
        }
        self.updated_at = Some(now);
        self.skipped += snapshot.skipped;
        self.meter
            .update(&snapshot.surveys, now, self.limits.remove_after);
        self.surveys = snapshot.surveys;

        for new in snapshot.observations {
            let bssid = new.bssid;
            let at = new.seen_at.unwrap_or(now).min(now);
            let noise = new.noise_dbm.or_else(|| {
                let survey = |s: &&ChannelSurvey| Some(s.frequency_mhz) == new.frequency_mhz;
                self.surveys.iter().find(survey)?.noise_dbm
            });
            let network = match self.networks.entry(bssid) {
                Entry::Vacant(entry) => {
                    changes.added.insert(bssid);
                    entry.insert(Network::new(&new, at))
                }
                Entry::Occupied(entry) => entry.into_mut(),
            };
            if at + SAME_SIGHTING < network.last_seen {
                // The kernel can list a network twice, for example with its
                // former channel.
                network.learn_name(&new.elements);
                continue;
            }
            network.update(new, at, noise, self.limits.history);
            if !changes.added.contains(&bssid) {
                changes.updated.insert(bssid);
            }
        }
        self.expire(now, remove_after, &mut changes);
        changes
    }

    fn expire(&mut self, now: SystemTime, remove_after: Option<Duration>, changes: &mut Changes) {
        let stale_after = self.limits.stale_after;
        let is_older = |network: &Network, limit: Option<Duration>| {
            let age = now.duration_since(network.last_seen).unwrap_or_default();
            limit.is_some_and(|limit| age >= limit)
        };
        self.networks.retain(|bssid, network| {
            if is_older(network, remove_after) {
                if !changes.added.remove(bssid) {
                    changes.removed.insert(*bssid);
                }
                changes.updated.remove(bssid);
                return false;
            }
            let state = if is_older(network, stale_after) {
                State::Stale
            } else {
                State::Active
            };
            if network.state != state {
                network.state = state;
                if !changes.added.contains(bssid) {
                    changes.updated.insert(*bssid);
                }
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Bssid = Bssid([0x02, 0, 0, 0, 0, 1]);

    fn time(ms: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(1_000_000 + ms)
    }

    fn seen(ms: u64, dbm: i32, elements: &[u8]) -> Observation {
        Observation {
            bssid: A,
            frequency_mhz: Some(2412),
            signal: Some(Signal::Mbm(dbm * 100)),
            noise_dbm: None,
            seen_at: Some(time(ms)),
            associated: false,
            beacon_interval_tu: Some(100),
            capability: Some(1),
            elements: elements.to_vec(),
            elements_from: ElementsFrom::Unknown,
            beacon_elements: None,
        }
    }

    fn snapshot(ms: u64, observations: Vec<Observation>) -> Snapshot {
        Snapshot {
            taken_at: time(ms),
            observations,
            surveys: Vec::new(),
            skipped: 0,
        }
    }

    fn list() -> NetworkList {
        NetworkList::new(Limits {
            stale_after: Some(Duration::from_secs(10)),
            remove_after: Some(Duration::from_secs(20)),
            history: 3,
        })
    }

    fn name(list: &NetworkList) -> String {
        list.get(A).unwrap().ssid().unwrap().to_string()
    }

    #[test]
    fn merges_by_bssid() {
        let mut list = list();
        let changes = list.update(snapshot(0, vec![seen(0, -50, b"\0\x01x")]));
        assert_eq!(changes.added, [A].into());
        let changes = list.update(snapshot(5000, vec![seen(4000, -60, b"\0\x01y")]));
        assert_eq!((changes.added.len(), changes.updated), (0, [A].into()));
        let network = list.get(A).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(network.signal, Some(Signal::Mbm(-6000)));
        assert_eq!(
            (network.first_seen, network.last_seen),
            (time(0), time(4000))
        );
        assert_eq!(network.history.len(), 2);
        assert_eq!(name(&list), "y");
        assert_eq!(network.elements[0].raw, b"\0\x01y");
    }

    #[test]
    fn rereading_a_sighting_adds_no_history() {
        let mut list = list();
        for offset in [20, 0, 40, 10] {
            list.update(snapshot(5000 + offset, vec![seen(offset, -50, b"")]));
        }
        assert_eq!(list.get(A).unwrap().history.len(), 1);
    }

    #[test]
    fn channel_use_is_measured_between_two_scans() {
        let mut list = list();
        let survey = |active, busy| ChannelSurvey {
            frequency_mhz: 2412,
            noise_dbm: None,
            active_ms: Some(active),
            busy_ms: Some(busy),
        };
        for (ms, survey) in [(0, survey(500, 400)), (5000, survey(600, 430))] {
            assert!(list.measured().is_empty());
            let mut snapshot = snapshot(ms, Vec::new());
            snapshot.surveys = vec![survey];
            list.update(snapshot);
        }
        assert_eq!(list.measured()[&2412].share, 0.3);
        // Drivers without statistics, for as long as networks are kept.
        list.update(snapshot(30_000, Vec::new()));
        assert!(list.measured().is_empty());
    }

    #[test]
    fn history_is_limited() {
        let mut list = list();
        for i in 0..10 {
            list.update(snapshot(i * 1000, vec![seen(i * 1000, -(i as i32), b"")]));
        }
        let kept: Vec<_> = list.get(A).unwrap().history.iter().map(|s| s.at).collect();
        assert_eq!(kept, [time(7000), time(8000), time(9000)]);
    }

    #[test]
    fn stale_then_removed_then_back() {
        let mut list = list();
        list.update(snapshot(0, vec![seen(0, -50, b"")]));
        assert_eq!(list.update(snapshot(9000, vec![])), Changes::default());
        assert_eq!(list.update(snapshot(10_000, vec![])).updated, [A].into());
        assert_eq!(list.get(A).unwrap().state, State::Stale);
        list.update(snapshot(11_000, vec![seen(11_000, -50, b"")]));
        assert_eq!(list.get(A).unwrap().state, State::Active);
        assert_eq!(list.update(snapshot(31_000, vec![])).removed, [A].into());
        assert!(list.is_empty());
        // What is already too old is neither added nor removed.
        let changes = list.update(snapshot(60_000, vec![seen(0, -50, b"")]));
        assert_eq!(changes, Changes::default());
        assert!(list.is_empty());
    }

    #[test]
    fn failed_scans_remove_nothing() {
        let mut list = list();
        list.update(snapshot(0, vec![seen(0, -50, b"")]));
        let changes = list.update_without_scan(snapshot(60_000, vec![]));
        assert_eq!((changes.updated, changes.removed), ([A].into(), [].into()));
        assert_eq!(list.get(A).unwrap().state, State::Stale);
        assert_eq!(list.update(snapshot(61_000, vec![])).removed, [A].into());
    }

    #[test]
    fn outdated_double_is_ignored() {
        let mut list = list();
        let mut old = seen(0, -80, b"\0\x03Old");
        old.frequency_mhz = Some(2462);
        list.update(snapshot(5000, vec![seen(4000, -50, b"\0\x03New"), old]));
        let network = list.get(A).unwrap();
        assert_eq!(network.frequency_mhz, Some(2412));
        assert_eq!((name(&list).as_str(), network.history.len()), ("New", 1));
    }

    #[test]
    fn hidden_name_is_learned() {
        let mut list = list();
        let mut beacon = seen(0, -50, b"\0\0\x03\x01\x01");
        beacon.elements_from = ElementsFrom::Beacon;
        let mut answer = seen(200, -50, b"\0\x03Me!");
        answer.elements_from = ElementsFrom::ProbeResponse;
        list.update(snapshot(100, vec![beacon.clone()]));
        assert_eq!(name(&list), "(hidden)");
        list.update(snapshot(300, vec![answer.clone()]));
        assert_eq!(name(&list), "Me!");
        beacon.seen_at = Some(time(400));
        list.update(snapshot(400, vec![beacon.clone()]));
        let network = list.get(A).unwrap();
        assert!(network.is_hidden());
        assert_eq!(network.elements.len(), 2, "still those of the beacon");
        assert_eq!(name(&list), "Me!");

        // The other way round.
        let mut list = self::list();
        answer.seen_at = Some(time(0));
        list.update(snapshot(400, vec![answer, beacon]));
        assert_eq!(name(&list), "Me!");
        assert!(list.get(A).unwrap().is_hidden());
    }

    #[test]
    fn noise_comes_from_the_frame_or_the_survey() {
        let mut list = list();
        let mut s = snapshot(0, vec![seen(0, -50, b"")]);
        list.update(s.clone());
        assert_eq!(list.get(A).unwrap().snr_db(), None);
        s.surveys = vec![ChannelSurvey {
            frequency_mhz: 2412,
            noise_dbm: Some(-90),
            active_ms: None,
            busy_ms: None,
        }];
        list.update(s.clone());
        assert_eq!(list.get(A).unwrap().snr_db(), Some(40.0));
        s.observations[0].noise_dbm = Some(-80);
        list.update(s.clone());
        assert_eq!(list.get(A).unwrap().snr_db(), Some(30.0));
        s.observations[0].signal = Some(Signal::Unitless(70));
        list.update(s);
        assert_eq!(list.get(A).unwrap().snr_db(), None);
    }

    #[test]
    fn clock_set_back() {
        let mut list = list();
        list.update(snapshot(100_000, vec![seen(100_000, -50, b"")]));
        list.update(snapshot(0, vec![seen(0, -60, b"")]));
        let network = list.get(A).unwrap();
        assert_eq!(network.signal, Some(Signal::Mbm(-6000)));
        assert_eq!(network.last_seen, time(0));
        assert_eq!(network.history.len(), 1);
    }

    #[test]
    fn time_in_the_future_is_not_believed() {
        let mut list = list();
        list.update(snapshot(0, vec![seen(99_000, -50, b"")]));
        assert_eq!(list.get(A).unwrap().last_seen, time(0));
    }

    #[test]
    fn files_do_not_age() {
        let mut list = NetworkList::new(Limits::file());
        list.update(snapshot(0, vec![seen(0, -50, b"")]));
        list.update(snapshot(1_000_000_000, vec![]));
        assert_eq!(list.get(A).unwrap().state, State::Active);
    }
}
