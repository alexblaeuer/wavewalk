// SPDX-License-Identifier: GPL-3.0-or-later

//! Puts networks into groups.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use wavewalk_ie::{Band, Ssid};

use crate::{Bssid, Row, State};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Grouping {
    #[default]
    None,
    Name,
    /// A guess. Always label it as such.
    AccessPoint,
    Vendor,
}

/// Stays the same from scan to scan.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GroupKey {
    Name(Vec<u8>),
    Hidden,
    NoValidName,
    /// The first address that was seen of it.
    AccessPoint(Bssid),
    Vendor(Option<&'static str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub key: GroupKey,
    /// Not safe as markup.
    pub title: String,
    pub members: BTreeSet<Bssid>,
}

impl Grouping {
    /// No groups for [`Grouping::None`]. Otherwise, each row is in one group.
    pub fn groups<'a>(
        self,
        rows: impl IntoIterator<Item = &'a Row>,
        access_points: &mut AccessPoints,
    ) -> Vec<Group> {
        let by = |rows: &mut dyn Iterator<Item = &'a Row>, key: fn(&Row) -> (GroupKey, String)| {
            let mut groups: HashMap<GroupKey, Group> = HashMap::new();
            for row in rows {
                let (key, title) = key(row);
                groups
                    .entry(key.clone())
                    .or_insert_with(|| Group {
                        key,
                        title,
                        members: BTreeSet::new(),
                    })
                    .members
                    .insert(row.bssid);
            }
            groups.into_values().collect()
        };
        let mut rows = rows.into_iter();
        match self {
            Self::None => Vec::new(),
            Self::Name => by(&mut rows, |row| match &row.ssid {
                Some(name @ Ssid::Name(bytes)) => (GroupKey::Name(bytes.clone()), name.to_string()),
                Some(Ssid::Hidden) => (GroupKey::Hidden, "Hidden networks".into()),
                None => (GroupKey::NoValidName, "No valid name".into()),
            }),
            Self::Vendor => by(&mut rows, |row| {
                let title = row.vendor.unwrap_or("Unknown vendor").into();
                (GroupKey::Vendor(row.vendor), title)
            }),
            Self::AccessPoint => access_points.groups(rows.collect()),
        }
    }
}

/// Guesses which networks are in the same device, from what they say about
/// each other and from similar addresses.
#[derive(Debug, Clone, Default)]
pub struct AccessPoints {
    /// To which group a network belonged last, so that keys do not change
    /// when networks come and go.
    known: HashMap<Bssid, Bssid>,
}

impl AccessPoints {
    fn groups(&mut self, rows: Vec<&Row>) -> Vec<Group> {
        let mut used = BTreeSet::new();
        let mut groups = Vec::new();
        let mut known = HashMap::new();
        for members in devices(&rows) {
            let old = members
                .iter()
                .filter_map(|row| self.known.get(&row.bssid))
                .find(|key| !used.contains(*key));
            let lowest = members.iter().map(|row| row.bssid).min();
            // A group that split off may find its address taken as a key.
            let free = || {
                let mut all = members.iter().map(|row| row.bssid);
                all.find(|bssid| !used.contains(bssid)).or(lowest)
            };
            let Some(key) = old.copied().or_else(free) else {
                continue;
            };
            used.insert(key);
            known.extend(members.iter().map(|row| (row.bssid, key)));
            groups.push(Group {
                key: GroupKey::AccessPoint(key),
                title: title(&members, lowest.unwrap_or(key)),
                members: members.iter().map(|row| row.bssid).collect(),
            });
        }
        // Forgets networks that are gone, so this cannot grow without end.
        self.known = known;
        groups
    }
}

/// Its names, and an address to tell several with the same names apart.
fn title(members: &[&Row], address: Bssid) -> String {
    const SHOWN: usize = 2;
    let names: BTreeSet<_> = members
        .iter()
        .filter(|row| row.has_name())
        .filter_map(|row| row.ssid.as_ref().map(ToString::to_string))
        .collect();
    let mut title: Vec<_> = names.iter().take(SHOWN).cloned().collect();
    if names.is_empty() {
        title.push("Hidden".into());
    } else if names.len() > SHOWN {
        title.push(format!("{} more", names.len() - SHOWN));
    }
    format!("{} · {address}", title.join(", "))
}

fn devices<'a>(rows: &[&'a Row]) -> Vec<Vec<&'a Row>> {
    let positions: HashMap<Bssid, usize> =
        rows.iter().enumerate().map(|(i, r)| (r.bssid, i)).collect();
    let mut sets = Sets((0..rows.len()).collect());

    // What the access points say themselves.
    let mut multi_link: HashMap<Bssid, usize> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(device) = row.multi_link_device {
            sets.join(index, *multi_link.entry(device).or_insert(index));
        }
        for relative in &row.relatives {
            if let Some(other) = positions.get(relative) {
                sets.join(index, *other);
            }
        }
    }

    // Access points take their addresses from one small block. The first byte
    // often differs, because additional networks get made-up addresses.
    let mut blocks: BTreeMap<[u8; 5], Vec<usize>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let [_, a, b, c, d, e] = row.bssid.0;
        blocks.entry([a, b, c, d, e >> 4]).or_default().push(index);
    }
    for block in blocks.into_values() {
        join_block(rows, block, 8, &mut sets);
    }

    let mut devices: BTreeMap<usize, Vec<&Row>> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        devices.entry(sets.find(index)).or_default().push(row);
    }
    devices.into_values().collect()
}

/// Joins the networks of an address block, or of its halves if they cannot
/// all be in one device.
fn join_block(rows: &[&Row], block: Vec<usize>, half: u8, sets: &mut Sets) {
    let members = block.iter().filter_map(|i| rows.get(*i).copied());
    if half > 0 && is_too_much(members) {
        let (upper, lower) = block
            .into_iter()
            .partition(|i| rows.get(*i).is_some_and(|r| r.bssid.0[5] & half != 0));
        join_block(rows, lower, half / 2, sets);
        join_block(rows, upper, half / 2, sets);
        return;
    }
    for pair in block.windows(2) {
        if let [a, b] = pair {
            sets.join(*a, *b);
        }
    }
}

/// One device has at most one radio for 2.4 GHz, one for 6 GHz and two for
/// 5 GHz.
fn is_too_much<'a>(rows: impl Iterator<Item = &'a Row>) -> bool {
    let mut channels: BTreeMap<Band, BTreeSet<Option<u32>>> = BTreeMap::new();
    // A stale entry may still show a former channel.
    for row in rows.filter(|row| row.state == State::Active) {
        if let Some(band) = row.band() {
            channels.entry(band).or_default().insert(row.primary_mhz);
        }
    }
    channels
        .iter()
        .any(|(band, channels)| channels.len() > if *band == Band::Ghz5 { 2 } else { 1 })
}

/// Which items belong together ("union-find").
struct Sets(Vec<usize>);

impl Sets {
    fn find(&self, mut item: usize) -> usize {
        while let Some(parent) = self.0.get(item)
            && *parent != item
        {
            item = *parent;
        }
        item
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        // The lower number stays on top, so this always ends.
        if let Some(parent) = self.0.get_mut(a.max(b)) {
            *parent = a.min(b);
        }
    }
}

/// The summary of a group.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub count: usize,
    /// As reported, without the antenna offset. `None` if no member has a
    /// signal in dBm.
    pub strongest_dbm: Option<f64>,
    pub channels: BTreeMap<Band, BTreeSet<u32>>,
}

impl Totals {
    pub fn new<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Self {
        let mut totals = Self::default();
        for row in rows {
            totals.count += 1;
            totals.strongest_dbm = [totals.strongest_dbm, row.dbm()]
                .into_iter()
                .flatten()
                .max_by(f64::total_cmp);
            if let Some(band) = row.band() {
                let channels = totals.channels.entry(band).or_default();
                channels.extend(row.channel_number());
            }
        }
        totals
    }

    /// For example `2.4, 5 GHz`. Empty if none is known.
    pub fn bands(&self) -> String {
        let bands: Vec<_> = self.channels.keys().map(Band::to_string).collect();
        // The unit is needed only once.
        bands.join(", ").replace(" GHz,", ",")
    }

    /// For example `1, 6, 36`, from low to high frequencies.
    pub fn channels(&self) -> String {
        let channels: Vec<_> = self.channels.values().flatten().collect();
        let texts: Vec<_> = channels.iter().map(ToString::to_string).collect();
        texts.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;

    fn at(address: [u8; 6], mhz: u32, name: &str) -> Row {
        Row {
            bssid: Bssid(address),
            primary_mhz: Some(mhz),
            ..row(0, name, -50)
        }
    }

    /// The last bytes of the members of each group, sorted.
    fn split(rows: &[Row]) -> Vec<Vec<u8>> {
        let groups = Grouping::AccessPoint.groups(rows, &mut AccessPoints::default());
        let mut split: Vec<Vec<u8>> = groups
            .iter()
            .map(|g| g.members.iter().map(|b| b.0[5]).collect())
            .collect();
        split.iter_mut().for_each(|members| members.sort());
        split.sort();
        split
    }

    #[test]
    fn by_name_and_vendor() {
        let mut rows = vec![
            row(1, "a", -50),
            row(2, "b", -50),
            row(3, "a", -50),
            row(4, "", -50),
            row(5, "", -50),
            row(6, "Hidden networks", -50),
        ];
        rows[1].vendor = None;
        let groups = |by: Grouping| {
            let mut groups: Vec<_> = by
                .groups(&rows, &mut AccessPoints::default())
                .into_iter()
                .map(|g| (g.title, g.members.len()))
                .collect();
            groups.sort();
            groups
        };
        let expected = [
            ("Hidden networks", 1),
            ("Hidden networks", 2),
            ("a", 2),
            ("b", 1),
        ];
        assert_eq!(
            groups(Grouping::Name),
            expected.map(|(t, n)| (t.to_owned(), n))
        );
        let expected = [("Alpnet", 5), ("Unknown vendor", 1)];
        assert_eq!(
            groups(Grouping::Vendor),
            expected.map(|(t, n)| (t.to_owned(), n))
        );
        assert_eq!(groups(Grouping::None), []);
    }

    #[test]
    fn similar_addresses_are_one_device() {
        let rows = [
            at([0x00, 1, 2, 3, 4, 0x10], 2412, "x"),
            at([0x06, 1, 2, 3, 4, 0x10], 2412, "guest"),
            at([0x00, 1, 2, 3, 4, 0x11], 5180, "x"),
            at([0x00, 1, 2, 3, 4, 0x12], 5955, "x"),
            at([0x00, 1, 2, 3, 4, 0x20], 2412, "x"),
            at([0x00, 1, 2, 3, 5, 0x13], 2412, "x"),
        ];
        assert_eq!(
            split(&rows),
            [vec![0x10, 0x10, 0x11, 0x12], vec![0x13], vec![0x20]]
        );
    }

    #[test]
    fn two_radios_of_a_band_are_two_devices() {
        // Two devices whose addresses follow each other.
        let mut rows = vec![
            at([0, 1, 2, 3, 4, 0x10], 2412, "x"),
            at([0, 1, 2, 3, 4, 0x11], 5180, "x"),
            at([0, 1, 2, 3, 4, 0x18], 2437, "x"),
            at([0, 1, 2, 3, 4, 0x19], 5500, "x"),
        ];
        assert_eq!(split(&rows), [[0x10, 0x11], [0x18, 0x19]]);
        // A former channel says nothing.
        rows[0].state = State::Stale;
        assert_eq!(split(&rows).len(), 1);
    }

    #[test]
    fn what_they_say_counts_more() {
        let mut rows = [
            at([0, 1, 2, 3, 4, 0x01], 2412, "x"),
            at([0, 9, 9, 9, 9, 0x02], 5180, "x"),
            at([0, 8, 8, 8, 8, 0x03], 5955, "x"),
            at([0, 7, 7, 7, 7, 0x04], 5955, "y"),
        ];
        rows[0].relatives = vec![rows[1].bssid, Bssid([9; 6])];
        rows[1].multi_link_device = Some(Bssid([2; 6]));
        rows[2].multi_link_device = Some(Bssid([2; 6]));
        assert_eq!(split(&rows), [vec![1, 2, 3], vec![4]]);
    }

    #[test]
    fn keys_do_not_change() {
        let rows = [
            at([0, 1, 2, 3, 4, 0x10], 2412, "x"),
            at([0, 1, 2, 3, 4, 0x11], 5180, "x"),
            at([0, 1, 2, 3, 4, 0x0f], 5180, "other"),
        ];
        let mut state = AccessPoints::default();
        let mut key_of = |rows: &[Row], bssid| {
            let groups = Grouping::AccessPoint.groups(rows, &mut state);
            let keys: BTreeSet<_> = groups.iter().map(|g| format!("{:?}", g.key)).collect();
            assert_eq!(keys.len(), groups.len(), "no key twice");
            let group = groups.into_iter().find(|g| g.members.contains(&bssid));
            group.unwrap().key
        };
        let second = rows[1].bssid;
        let key = key_of(&rows[1..], second);
        assert_eq!(key_of(&rows, second), key, "a lower address came");
        assert_eq!(key_of(&rows[1..], second), key, "and went");
    }

    #[test]
    fn a_split_gives_two_keys() {
        let mut rows = [
            at([0, 1, 2, 3, 4, 0x10], 2412, "x"),
            at([0, 1, 2, 3, 4, 0x18], 2412, "x"),
        ];
        let mut state = AccessPoints::default();
        assert_eq!(Grouping::AccessPoint.groups(&rows, &mut state).len(), 1);
        rows[1].primary_mhz = Some(2437);
        let groups = Grouping::AccessPoint.groups(&rows, &mut state);
        assert_eq!(groups.len(), 2);
        assert_ne!(groups[0].key, groups[1].key);
    }

    #[test]
    fn titles() {
        let names = |names: &[&str]| {
            let rows: Vec<_> = names.iter().zip(0..).map(|(n, i)| row(i, n, -50)).collect();
            title(&rows.iter().collect::<Vec<_>>(), rows[0].bssid)
        };
        assert_eq!(names(&["b", "a", "a"]), "a, b · 02:00:5e:00:ab:00");
        assert_eq!(
            names(&["a", "b", "c", "d"]),
            "a, b, 2 more · 02:00:5e:00:ab:00"
        );
        assert_eq!(names(&["", ""]), "Hidden · 02:00:5e:00:ab:00");
    }

    #[test]
    fn totals() {
        let mut silent = at([1; 6], 2437, "x");
        silent.signal = None;
        let mut rows = vec![
            at([2; 6], 5180, "x"),
            silent,
            at([3; 6], 2412, "x"),
            at([4; 6], 2412, "x"),
        ];
        rows[2].signal = Some(crate::Signal::Mbm(-4000));
        let totals = Totals::new(&rows);
        assert_eq!((totals.count, totals.strongest_dbm), (4, Some(-40.0)));
        assert_eq!(totals.bands(), "2.4, 5 GHz");
        assert_eq!(totals.channels(), "1, 6, 36");
        assert_eq!(Totals::new(&rows[1..2]).strongest_dbm, None);
    }
}
