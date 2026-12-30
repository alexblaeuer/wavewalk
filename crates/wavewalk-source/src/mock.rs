// SPDX-License-Identifier: GPL-3.0-or-later

use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use wavewalk_core::{
    Bssid, ChannelRule, ChannelSurvey, ElementsFrom, Observation, Signal, Snapshot, channels,
};
use wavewalk_ie::Band;

use crate::{Refresh, ScanSource, SourceError, SourceKind};

/// Invents networks that come, go and change their signal. The same seed
/// gives the same networks.
pub struct MockSource {
    networks: Vec<MockNetwork>,
    random: Random,
    /// Active and busy milliseconds by frequency. They only grow.
    counters: BTreeMap<u32, (u64, u64)>,
}

struct MockNetwork {
    bssid: Bssid,
    frequency_mhz: u32,
    capability: u16,
    elements: Vec<u8>,
    /// Around which the signal moves.
    dbm: i32,
    is_on: bool,
    /// It never goes away.
    is_fixed: bool,
    associated: bool,
}

const NAMES: [&str; 12] = [
    "Harbor",
    "Lantern",
    "Quarry",
    "Meadow",
    "Attic",
    "Orchard",
    "Café Nord",
    "Workshop",
    "Birch & Co",
    "<b>Tower</b>",
    "=1+1",
    "📡 Roof",
];

impl MockSource {
    pub fn new(count: u32, seed: u64) -> Self {
        let mut random = Random(seed | 1);
        let mut networks: Vec<_> = (0..count).map(|i| network(i, &mut random)).collect();
        // A home with two access points, and with something to improve.
        if networks.len() >= HOME_FROM {
            for (place, radio) in networks.iter_mut().zip(home()) {
                *place = radio;
            }
        }
        Self {
            networks,
            random,
            counters: BTreeMap::new(),
        }
    }

    /// Local rules as they could be in Europe, for [`Self::next_snapshot`].
    pub fn channel_rules() -> Vec<ChannelRule> {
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

    /// No survey for 6 GHz, as if the driver did not tell.
    fn surveys(&mut self) -> Vec<ChannelSurvey> {
        let mut surveys = Vec::new();
        for band in [Band::Ghz2, Band::Ghz5] {
            for (_, mhz) in channels(band) {
                let on_it = self.networks.iter().filter(|n| n.frequency_mhz == mhz);
                let count = u64::try_from(on_it.count()).unwrap_or(u64::MAX);
                let more = u64::from(self.random.below(6));
                let (active, busy) = self.counters.entry(mhz).or_default();
                *active += 100;
                *busy += (count.saturating_mul(6) + more).min(95);
                surveys.push(ChannelSurvey {
                    frequency_mhz: mhz,
                    noise_dbm: (band == Band::Ghz2).then_some(-92),
                    active_ms: Some(*active),
                    busy_ms: Some(*busy),
                });
            }
        }
        surveys
    }

    /// The next state of all networks, at a time of choice.
    pub fn next_snapshot(&mut self, taken_at: SystemTime) -> Snapshot {
        let mut observations = Vec::new();
        for network in &mut self.networks {
            // On average, 1 of 40 goes, and 1 of 8 comes back.
            let odds = if network.is_on { 40 } else { 8 };
            if self.random.below(odds) == 0 && !network.is_fixed {
                network.is_on = !network.is_on;
            }
            if !network.is_on {
                continue;
            }
            network.dbm = (network.dbm + self.random.between(-2, 2)).clamp(-93, -30);
            let dbm = network.dbm + self.random.between(-3, 3);
            let ago = Duration::from_millis(self.random.below(2000).into());
            observations.push(Observation {
                bssid: network.bssid,
                frequency_mhz: Some(network.frequency_mhz),
                signal: Some(Signal::Mbm(dbm * 100)),
                noise_dbm: None,
                seen_at: taken_at.checked_sub(ago),
                associated: network.associated,
                beacon_interval_tu: Some(100),
                capability: Some(network.capability),
                elements: network.elements.clone(),
                elements_from: ElementsFrom::Beacon,
                beacon_elements: None,
            });
        }
        Snapshot {
            taken_at,
            observations,
            surveys: self.surveys(),
            skipped: 0,
        }
    }
}

impl ScanSource for MockSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Mock
    }

    fn refresh(&mut self, _timeout: Duration) -> Result<Refresh, SourceError> {
        Ok(Refresh::Completed { channels: None })
    }

    fn snapshot(&mut self) -> Result<Snapshot, SourceError> {
        Ok(self.next_snapshot(SystemTime::now()))
    }
}

/// A list shorter than this has no room for the home.
const HOME_FROM: usize = 12;

/// The radios of the invented home. The names are not safe as markup, and one
/// access point has old settings.
fn home() -> [MockNetwork; 5] {
    let radio = |device: u8, radio: u8, mhz: u32, dbm, channel: &[u8], methods: &[u8], use_: u8| {
        let mut e = Vec::new();
        element(&mut e, 0, b"Lantern Home");
        let is_2ghz = mhz < 3000;
        if is_2ghz {
            element(&mut e, 1, &[0x82, 0x84, 0x8b, 0x96, 0x24, 0x30, 0x48, 0x6c]);
        } else {
            element(&mut e, 1, &[0x8c, 0x12, 0x98, 0x24, 0xb0, 0x48, 0x60, 0x6c]);
        }
        element(&mut e, 11, &[device, 0, use_, 0, 0]);
        rsn(&mut e, methods);
        let mut ht = [0; 26];
        [ht[0], ht[3], ht[4]] = [0x6e, 0xff, 0xff];
        element(&mut e, 45, &ht);
        // The elements for the channel come from the caller.
        e.extend(channel);
        let mut he = [0; 22];
        [he[0], he[7]] = [35, 0x04];
        [he[18], he[19], he[20], he[21]] = [0xfa, 0xff, 0xfa, 0xff];
        element(&mut e, 255, &he);
        // The name in the form of one vendor.
        let name = if device == 1 { "Hallway" } else { "Office" };
        let mut named = vec![0x00, 0x0b, 0x86, 1, 3, 0];
        named.extend(name.as_bytes());
        element(&mut e, 221, &named);
        MockNetwork {
            bssid: Bssid([0x02, 0x00, 0x5e, 0xa0, device, radio]),
            frequency_mhz: mhz,
            capability: 0x0411,
            elements: e,
            dbm,
            is_on: true,
            is_fixed: true,
            associated: device == 1 && radio == 1,
        }
    };
    let ht = |primary: u8, offset: u8| {
        let mut out = Vec::new();
        let mut body = [0; 22];
        [body[0], body[1]] = [primary, offset];
        element(&mut out, 61, &body);
        out
    };
    let vht = |primary: u8, center: u8| {
        let mut out = ht(primary, 5);
        element(
            &mut out,
            191,
            &[0xb2, 0x01, 0x80, 0x0f, 0xfa, 0xff, 0, 0, 0xfa, 0xff, 0, 0],
        );
        element(&mut out, 192, &[1, center, 0, 0xfc, 0xff]);
        out
    };
    // HE operation with the part for 6 GHz: channel 37 with 80 MHz.
    let mut six = Vec::new();
    element(
        &mut six,
        255,
        &[36, 0, 0, 0x02, 0, 0xfc, 0xff, 37, 0x02, 39, 0, 6],
    );
    [
        radio(1, 0, 2427, -47, &ht(4, 0), &[2, 8], 104),
        radio(1, 1, 5180, -49, &vht(36, 42), &[2, 8], 46),
        radio(1, 2, 6135, -58, &six, &[8], 8),
        radio(2, 0, 2437, -62, &ht(6, 0), &[2], 112),
        radio(2, 1, 5220, -65, &ht(44, 5), &[2], 54),
    ]
}

fn network(index: u32, random: &mut Random) -> MockNetwork {
    let [_, a, b, c] = index.to_be_bytes();
    let bssid = Bssid([0x02, 0x00, 0x5e, a, b, c]);
    let mut e = Vec::new();

    let name = match random.below(12) {
        0 => String::new(),
        _ => {
            let position = usize::try_from(random.below(12)).unwrap_or(0);
            let name = NAMES.get(position).copied().unwrap_or("Mock");
            match random.below(3) {
                0 => name.to_owned(),
                _ => format!("{name} {}", random.below(40)),
            }
        }
    };
    element(&mut e, 0, name.as_bytes());

    let on_5ghz = random.below(5) < 3;
    let channel = if on_5ghz {
        random.pick(&[36, 52, 100, 116, 132])
    } else {
        random.pick(&[1, 1, 6, 6, 11, 11, 3, 9])
    };
    let frequency_mhz = if on_5ghz { 5000 } else { 2407 } + 5 * u32::from(channel);
    if on_5ghz {
        element(&mut e, 1, &[0x8c, 0x12, 0x98, 0x24, 0xb0, 0x48, 0x60, 0x6c]);
    } else {
        element(&mut e, 1, &[0x82, 0x84, 0x8b, 0x96, 0x24, 0x30, 0x48, 0x6c]);
        element(&mut e, 3, &[channel]);
    }
    if random.below(2) == 0 {
        let stations = random.pick(&[0, 1, 4, 23]);
        let busy = random.pick(&[10, 60, 130, 210]);
        element(&mut e, 11, &[stations, 0, busy, 0, 0]);
    }

    let mut capability = 0x0411;
    match random.below(8) {
        0 => capability = 0x0401, // open
        1..=4 => rsn(&mut e, &[2]),
        5..=6 => rsn(&mut e, &[2, 8]),
        _ => rsn(&mut e, &[8]),
    }

    // Two streams, 40 MHz upwards from the primary channel on 5 GHz.
    let mut ht = [0; 26];
    [ht[0], ht[3], ht[4]] = [0x6e, 0xff, 0xff];
    element(&mut e, 45, &ht);
    let mut ht_operation = [0; 22];
    [ht_operation[0], ht_operation[1]] = [channel, if on_5ghz { 5 } else { 0 }];
    element(&mut e, 61, &ht_operation);
    if on_5ghz && random.below(4) > 0 {
        element(
            &mut e,
            191,
            &[0xb2, 0x01, 0x80, 0x0f, 0xfa, 0xff, 0, 0, 0xfa, 0xff, 0, 0],
        );
        element(&mut e, 192, &[1, channel + 6, 0, 0xfc, 0xff]);
        if random.below(2) == 0 {
            let mut he = [0; 22];
            [he[0], he[7]] = [35, 0x04];
            [he[18], he[19], he[20], he[21]] = [0xfa, 0xff, 0xfa, 0xff];
            element(&mut e, 255, &he);
        }
    }

    MockNetwork {
        bssid,
        frequency_mhz,
        capability,
        elements: e,
        dbm: random.between(-90, -40),
        is_on: true,
        is_fixed: false,
        associated: false,
    }
}

fn element(out: &mut Vec<u8>, id: u8, body: &[u8]) {
    if let Ok(len) = u8::try_from(body.len()) {
        out.extend([id, len]);
        out.extend(body);
    }
}

fn rsn(out: &mut Vec<u8>, methods: &[u8]) {
    let mut body = vec![1, 0, 0, 0x0f, 0xac, 4, 1, 0, 0, 0x0f, 0xac, 4];
    body.extend([u8::try_from(methods.len()).unwrap_or(0), 0]);
    for method in methods {
        body.extend([0, 0x0f, 0xac, *method]);
    }
    body.extend([0x80, 0]);
    element(out, 48, &body);
}

/// Good enough to look varied (xorshift). Not for anything secret.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from((self.0 >> 32) % u64::from(limit.max(1))).unwrap_or(0)
    }

    fn between(&mut self, low: i32, high: i32) -> i32 {
        low + i32::try_from(self.below(high.abs_diff(low) + 1)).unwrap_or(0)
    }

    fn pick(&mut self, choices: &[u8]) -> u8 {
        let position = self.below(u32::try_from(choices.len()).unwrap_or(1));
        usize::try_from(position)
            .ok()
            .and_then(|p| choices.get(p).copied())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavewalk_core::{Limits, NetworkList, Row};
    use wavewalk_ie::Data;

    #[test]
    fn three_hundred_changing_networks() {
        let mut source = MockSource::new(300, 7);
        let mut list = NetworkList::new(Limits::live());
        let mut now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let (mut added, mut removed) = (0, 0);
        for _ in 0..200 {
            now += Duration::from_secs(10);
            let changes = list.update(source.next_snapshot(now));
            added += changes.added.len();
            removed += changes.removed.len();
        }
        assert!((200..=300).contains(&list.len()), "{}", list.len());
        assert!(added > 300 && removed > 0, "some went and came back");
        for network in list.iter() {
            assert!(network.elements.iter().all(|e| e.data != Data::Malformed));
            assert!(network.summary.channel.is_some());
            assert!(network.summary.max_rate_mbps.is_some());
        }
        assert!(!list.measured().is_empty());
        assert!(list.iter().any(|n| n.snr_db().is_some()));
        assert!(list.iter().any(|n| n.snr_db().is_none()));
    }

    #[test]
    fn a_home_that_stays() {
        let mut source = MockSource::new(20, 7);
        for seconds in 0..100 {
            let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + seconds);
            let mut list = NetworkList::new(Limits::live());
            list.update(source.next_snapshot(at));
            let rows: Vec<Row> = list.iter().map(Row::from).collect();
            let home: Vec<_> = rows.iter().filter(|r| r.name() == "Lantern Home").collect();
            let bands: Vec<_> = home.iter().filter_map(|r| r.band()).collect();
            use Band::*;
            assert_eq!(bands, [Ghz2, Ghz5, Ghz6, Ghz2, Ghz5]);
            let widths: Vec<_> = home
                .iter()
                .map(|r| r.channel.unwrap().width.mhz())
                .collect();
            assert_eq!(widths, [20, 80, 80, 20, 40]);
            assert_eq!(home.iter().filter(|r| r.associated).count(), 1);
            assert_eq!(home[0].ap_name.as_deref(), Some("Hallway"));
        }
    }

    #[test]
    fn same_seed_same_networks() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(9);
        let first = |seed| MockSource::new(20, seed).next_snapshot(at);
        assert_eq!(first(1), first(1));
        assert_ne!(first(1), first(3));
    }
}
