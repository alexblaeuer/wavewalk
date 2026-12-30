// SPDX-License-Identifier: GPL-3.0-or-later

//! What the views show of a network, as plain values and texts.

use std::{
    cmp::Ordering,
    time::{Duration, SystemTime},
};

use wavewalk_core::{Bssid, Network, Signal, State};
use wavewalk_ie::{Band, Channel, Generation, Ssid, channel_number};

pub const NOT_REPORTED: &str = "Not reported";

/// A copy of what is shown, without elements and history, so that it can be
/// sent to the interface thread.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub bssid: Bssid,
    /// `None` if the access point sent no valid name.
    pub ssid: Option<Ssid>,
    pub is_hidden: bool,
    pub vendor: Option<&'static str>,
    pub associated: bool,
    /// As reported, without the antenna offset.
    pub signal: Option<Signal>,
    pub primary_mhz: Option<u32>,
    pub channel: Option<Channel>,
    pub security: String,
    pub generation: Option<Generation>,
    pub max_rate_mbps: Option<f64>,
    pub last_seen: SystemTime,
    pub state: State,
}

impl From<&Network> for Row {
    fn from(network: &Network) -> Self {
        let summary = &network.summary;
        Self {
            bssid: network.bssid,
            ssid: network.ssid().cloned(),
            is_hidden: network.is_hidden(),
            vendor: network.vendor,
            associated: network.associated,
            signal: network.signal,
            primary_mhz: network.frequency_mhz,
            channel: summary.channel,
            security: summary.security.to_string(),
            generation: summary.generation,
            max_rate_mbps: summary.max_rate_mbps,
            last_seen: network.last_seen,
            state: network.state,
        }
    }
}

impl Row {
    /// The name as text. Hidden networks are labeled, never empty.
    pub fn name(&self) -> String {
        match &self.ssid {
            Some(name @ Ssid::Name(_)) if self.is_hidden => format!("{name} (hidden)"),
            Some(name @ Ssid::Name(_)) => name.to_string(),
            Some(Ssid::Hidden) => "Hidden network".into(),
            None => "No valid name".into(),
        }
    }

    pub fn has_name(&self) -> bool {
        matches!(self.ssid, Some(Ssid::Name(_)))
    }

    pub fn band(&self) -> Option<Band> {
        self.primary_mhz.and_then(Band::from_frequency)
    }

    pub fn channel_number(&self) -> Option<u32> {
        self.primary_mhz.and_then(channel_number)
    }

    pub fn dbm(&self) -> Option<f64> {
        self.signal?.dbm()
    }

    /// Band and channel, to tell radios with the same name apart.
    pub fn place(&self) -> String {
        match (self.band(), self.channel_number()) {
            (Some(band), Some(channel)) => format!("{band}, ch. {channel}"),
            (Some(band), None) => band.to_string(),
            _ => self.bssid.to_string(),
        }
    }

    /// `query` must come from [`normalize`].
    pub fn matches(&self, query: &str) -> bool {
        let is_in = |text: &str| normalize(text).contains(query);
        let bssid = self.bssid.to_string();
        is_in(&self.name())
            || self.vendor.is_some_and(is_in)
            || bssid.contains(query)
            || bssid.replace(':', "-").contains(query)
            || query.len() >= 4 && bssid.replace(':', "").contains(query)
    }
}

/// Makes texts comparable for the search.
pub fn normalize(text: &str) -> String {
    text.trim().to_lowercase()
}

/// How ages are told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    /// Relative to this moment.
    Live(SystemTime),
    /// Files have no "now".
    File,
}

/// What the display depends on apart from the network itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Context {
    pub clock: Clock,
    /// Added to every signal value in dBm.
    pub offset_db: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    Name,
    Bssid,
    Vendor,
    Signal,
    Channel,
    Width,
    Band,
    Security,
    Generation,
    MaxRate,
    LastSeen,
}

impl Column {
    pub const ALL: [Self; 11] = [
        Self::Name,
        Self::Bssid,
        Self::Vendor,
        Self::Signal,
        Self::Channel,
        Self::Width,
        Self::Band,
        Self::Security,
        Self::Generation,
        Self::MaxRate,
        Self::LastSeen,
    ];

    pub fn title(self, offset_db: f64) -> String {
        match self {
            Self::Name => "Name".into(),
            Self::Bssid => "BSSID".into(),
            Self::Vendor => "Vendor".into(),
            Self::Signal if offset_db != 0.0 => format!("Signal (dBm, {})", offset(offset_db)),
            Self::Signal => "Signal (dBm)".into(),
            Self::Channel => "Channel".into(),
            Self::Width => "Width (MHz)".into(),
            Self::Band => "Band".into(),
            Self::Security => "Security".into(),
            Self::Generation => "Wi-Fi".into(),
            Self::MaxRate => "Theoretical Mbit/s".into(),
            Self::LastSeen => "Last Seen".into(),
        }
    }

    pub fn is_numeric(self) -> bool {
        matches!(
            self,
            Self::Signal | Self::Channel | Self::Width | Self::MaxRate
        )
    }

    /// `None` if the value is not reported.
    pub fn text(self, row: &Row, context: &Context) -> Option<String> {
        match self {
            Self::Name => Some(row.name()),
            Self::Bssid => Some(row.bssid.to_string()),
            Self::Vendor => Some(row.vendor.unwrap_or("Unknown").to_owned()),
            Self::Signal => row.signal.map(|s| match s {
                // Some drivers give no unit. That must stay visible.
                Signal::Unitless(value) => format!("{value} of 100"),
                Signal::Mbm(mbm) => number(f64::from(mbm) / 100.0 + context.offset_db),
            }),
            Self::Channel => row.channel_number().map(|c| c.to_string()),
            Self::Width => row.channel.map(|c| {
                let text = c.width.to_string();
                text.strip_suffix(" MHz").unwrap_or(&text).to_owned()
            }),
            Self::Band => row.band().map(|b| b.to_string()),
            Self::Security => Some(row.security.clone()),
            Self::Generation => row.generation.map(|g| g.to_string()),
            Self::MaxRate => row.max_rate_mbps.map(|r| format!("{r:.0}")),
            Self::LastSeen => Some(match context.clock {
                Clock::Live(now) => {
                    age(now.duration_since(row.last_seen).unwrap_or(Duration::ZERO))
                }
                Clock::File => clock_time(row.last_seen),
            }),
        }
    }

    /// Values that are not reported count as the smallest.
    pub fn compare(self, a: &Row, b: &Row) -> Ordering {
        let float = |a: Option<f64>, b: Option<f64>| {
            let value = |v: Option<f64>| v.unwrap_or(f64::NEG_INFINITY);
            value(a).total_cmp(&value(b))
        };
        match self {
            Self::Name => {
                let key = |row: &Row| (row.has_name(), normalize(&row.name()));
                // Networks with a name come first.
                let (a, b) = (key(a), key(b));
                b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1))
            }
            Self::Bssid => a.bssid.cmp(&b.bssid),
            Self::Vendor => {
                let key = |row: &Row| row.vendor.map(normalize);
                key(a).cmp(&key(b))
            }
            Self::Signal => {
                let unitless = |row: &Row| match row.signal {
                    Some(Signal::Unitless(value)) => Some(value),
                    _ => None,
                };
                float(a.dbm(), b.dbm()).then_with(|| unitless(a).cmp(&unitless(b)))
            }
            // Channel numbers repeat between bands.
            Self::Channel => a
                .channel_number()
                .cmp(&b.channel_number())
                .then_with(|| a.primary_mhz.cmp(&b.primary_mhz)),
            Self::Width => {
                let key = |row: &Row| row.channel.map(|c| c.width.mhz());
                key(a).cmp(&key(b))
            }
            Self::Band => a.band().cmp(&b.band()),
            Self::Security => a.security.cmp(&b.security),
            Self::Generation => a.generation.cmp(&b.generation),
            Self::MaxRate => float(a.max_rate_mbps, b.max_rate_mbps),
            Self::LastSeen => a.last_seen.cmp(&b.last_seen),
        }
    }
}

/// A whole number with a real minus sign.
pub fn number(value: f64) -> String {
    // Avoids "-0".
    format!("{:.0}", value.round() + 0.0).replace('-', "−")
}

/// An antenna offset, always with its sign.
pub fn offset(db: f64) -> String {
    let sign = if db < 0.0 { '−' } else { '+' };
    format!("{sign}{} dB", db.abs())
}

pub fn age(age: Duration) -> String {
    match age.as_secs() {
        // Scans are several seconds apart, so finer steps say nothing.
        0..10 => "Now".into(),
        s @ 10..60 => format!("{} s ago", s / 5 * 5),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

/// Local time of day.
pub fn clock_time(at: SystemTime) -> String {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .and_then(|s| gtk::glib::DateTime::from_unix_local(s).ok())
        .and_then(|t| t.format("%H:%M:%S").ok())
        .map_or("Unknown".into(), Into::into)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use wavewalk_ie::Width;

    pub fn row(last_byte: u8, name: &str, dbm: i32) -> Row {
        Row {
            bssid: Bssid([0x02, 0, 0x5e, 0, 0xab, last_byte]),
            ssid: Ssid::new(name.as_bytes()),
            is_hidden: name.is_empty(),
            vendor: Some("Alpnet"),
            associated: false,
            signal: Some(Signal::Mbm(dbm * 100)),
            primary_mhz: Some(5180),
            channel: Some(Channel {
                primary_mhz: 5180,
                width: Width::Mhz80,
                center_mhz: 5210,
                second_center_mhz: None,
                disabled_subchannels: 0,
            }),
            security: "WPA2 Personal".into(),
            generation: Some(Generation::Wifi5),
            max_rate_mbps: Some(866.7),
            last_seen: SystemTime::UNIX_EPOCH,
            state: State::Active,
        }
    }

    const PLAIN: Context = Context {
        clock: Clock::Live(SystemTime::UNIX_EPOCH),
        offset_db: 0.0,
    };

    #[test]
    fn texts() {
        let mut row = row(1, "Home", -48);
        let texts = |row: &Row| Column::ALL.map(|c| c.text(row, &PLAIN));
        let expected = [
            "Home",
            "02:00:5e:00:ab:01",
            "Alpnet",
            "−48",
            "36",
            "80",
            "5 GHz",
            "WPA2 Personal",
            "Wi-Fi 5",
            "867",
            "Now",
        ];
        assert_eq!(texts(&row), expected.map(|t| Some(t.to_owned())));

        row.signal = None;
        row.primary_mhz = None;
        row.channel = None;
        row.generation = None;
        row.max_rate_mbps = None;
        let missing: Vec<_> = Column::ALL
            .into_iter()
            .filter(|c| c.text(&row, &PLAIN).is_none())
            .collect();
        use Column::*;
        assert_eq!(missing, [Signal, Channel, Width, Band, Generation, MaxRate]);
    }

    #[test]
    fn hidden_networks_are_labeled() {
        let mut row = row(1, "", -48);
        assert_eq!(row.name(), "Hidden network");
        row.ssid = Ssid::new(b"Told");
        assert_eq!(row.name(), "Told (hidden)");
        row.ssid = None;
        assert_eq!(row.name(), "No valid name");
    }

    #[test]
    fn offset_changes_only_dbm() {
        let mut row = row(1, "Home", -48);
        let context = Context {
            offset_db: 2.5,
            ..PLAIN
        };
        let text = |row: &Row| Column::Signal.text(row, &context).unwrap();
        assert_eq!(text(&row), "−46");
        row.signal = Some(Signal::Unitless(70));
        assert_eq!(text(&row), "70 of 100");
        assert_eq!(Column::Signal.title(2.5), "Signal (dBm, +2.5 dB)");
        assert_eq!(Column::Signal.title(-3.0), "Signal (dBm, −3 dB)");
        assert_eq!(Column::Signal.title(0.0), "Signal (dBm)");
    }

    #[test]
    fn search() {
        let row = row(1, "Café <b>Nord", -48);
        for query in [
            "café", "<b>", "ALPNET", "5e:00", "5E-00", "02005e", " nord ",
        ] {
            assert!(row.matches(&normalize(query)), "{query}");
        }
        for query in ["south", "0200ff", "005"] {
            assert!(!row.matches(&normalize(query)), "{query}");
        }
    }

    #[test]
    fn order() {
        let strong = row(1, "b", -40);
        let weak = row(2, "A", -80);
        let mut unitless = row(3, "", -1);
        unitless.signal = Some(Signal::Unitless(99));
        let mut silent = row(4, "c", -1);
        silent.signal = None;
        let sorted = |column: Column| {
            let mut rows = [&strong, &unitless, &silent, &weak];
            rows.sort_by(|a, b| column.compare(a, b));
            rows.map(|r| r.bssid.0[5])
        };
        assert_eq!(sorted(Column::Signal), [4, 3, 2, 1]);
        assert_eq!(sorted(Column::Name), [2, 1, 4, 3]);
        assert_eq!(sorted(Column::Bssid), [1, 2, 3, 4]);
    }

    #[test]
    fn small_texts() {
        assert_eq!(number(-0.2), "0");
        let seconds = |s| age(Duration::from_secs(s));
        assert_eq!(
            [seconds(3), seconds(47), seconds(125), seconds(7300)],
            ["Now", "45 s ago", "2 min ago", "2 h ago"]
        );
    }
}
