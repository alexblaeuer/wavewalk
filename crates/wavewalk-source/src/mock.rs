// SPDX-License-Identifier: GPL-3.0-or-later

use std::time::{Duration, SystemTime};

use wavewalk_core::{Bssid, ElementsFrom, Observation, Signal, Snapshot};

use crate::{Refresh, ScanSource, SourceError, SourceKind};

/// Invents networks that come, go and change their signal. The same seed
/// gives the same networks.
pub struct MockSource {
    networks: Vec<MockNetwork>,
    random: Random,
}

struct MockNetwork {
    bssid: Bssid,
    frequency_mhz: u32,
    capability: u16,
    elements: Vec<u8>,
    /// Around which the signal moves.
    dbm: i32,
    is_on: bool,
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
        let networks = (0..count).map(|i| network(i, &mut random)).collect();
        Self { networks, random }
    }

    /// The next state of all networks, at a time of choice.
    pub fn next_snapshot(&mut self, taken_at: SystemTime) -> Snapshot {
        let mut observations = Vec::new();
        for network in &mut self.networks {
            // On average, 1 of 40 goes, and 1 of 8 comes back.
            let odds = if network.is_on { 40 } else { 8 };
            if self.random.below(odds) == 0 {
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
                associated: false,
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
            surveys: Vec::new(),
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
    use wavewalk_core::{Limits, NetworkList};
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
    }

    #[test]
    fn same_seed_same_networks() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(9);
        let first = |seed| MockSource::new(20, seed).next_snapshot(at);
        assert_eq!(first(1), first(1));
        assert_ne!(first(1), first(3));
    }
}
