// SPDX-License-Identifier: GPL-3.0-or-later

//! The values of a network that columns, filters and exports can use.

use std::{cmp::Ordering, time::SystemTime};

use serde::{Deserialize, Serialize};
use wavewalk_ie::{Band, Generation, Pmf};

use crate::{Row, SecurityClass, Signal, State, normalize};

/// One value of a network. The names are used in the settings file, so do not
/// rename one without reading the old name too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Field {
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

    ApName,
    ChannelUse,
    Stations,
    Noise,
    Snr,
    Streams,
    Frequency,
    CenterFrequency,
    SecurityClass,
    KeyManagement,
    Ciphers,
    ProtectedFrames,
    Wps,
    DeviceName,
    Country,
    Rates,
    LegacyRates,
    BeaconInterval,
    DtimPeriod,
    #[serde(rename = "802-11k")]
    RoamingK,
    #[serde(rename = "802-11v")]
    RoamingV,
    #[serde(rename = "802-11r")]
    RoamingR,
    MobilityDomain,
    BssColor,
    MultiLinkDevice,
    Hidden,
    Connected,
    Own,
    Status,
    FirstSeen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// A text out of [`Field::choices`].
    Choice,
    Number,
    Flag,
    /// Cannot be filtered, because it would change with the clock.
    Time,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Number(f64),
    Flag(bool),
    Time(SystemTime),
}

impl Field {
    /// The first [`Self::DEFAULT_COLUMNS`] are shown unless chosen otherwise.
    pub const ALL: [Self; 41] = [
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
        Self::ApName,
        Self::ChannelUse,
        Self::Stations,
        Self::Noise,
        Self::Snr,
        Self::Streams,
        Self::Frequency,
        Self::CenterFrequency,
        Self::SecurityClass,
        Self::KeyManagement,
        Self::Ciphers,
        Self::ProtectedFrames,
        Self::Wps,
        Self::DeviceName,
        Self::Country,
        Self::Rates,
        Self::LegacyRates,
        Self::BeaconInterval,
        Self::DtimPeriod,
        Self::RoamingK,
        Self::RoamingV,
        Self::RoamingR,
        Self::MobilityDomain,
        Self::BssColor,
        Self::MultiLinkDevice,
        Self::Hidden,
        Self::Connected,
        Self::Own,
        Self::Status,
        Self::FirstSeen,
    ];
    pub const DEFAULT_COLUMNS: usize = 11;

    /// Without the unit.
    pub fn title(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Bssid => "BSSID",
            Self::Vendor => "Vendor",
            Self::Signal => "Signal",
            Self::Channel => "Channel",
            Self::Width => "Width",
            Self::Band => "Band",
            Self::Security => "Security",
            Self::Generation => "Wi-Fi",
            Self::MaxRate => "Theoretical Rate",
            Self::LastSeen => "Last Seen",
            Self::ApName => "AP Name",
            // Two more values of this kind will come from other sources.
            Self::ChannelUse => "Channel Use Reported by AP",
            Self::Stations => "Stations",
            Self::Noise => "Noise",
            Self::Snr => "SNR",
            Self::Streams => "Streams",
            Self::Frequency => "Frequency",
            Self::CenterFrequency => "Center Frequency",
            Self::SecurityClass => "Security Level",
            Self::KeyManagement => "Key Management",
            Self::Ciphers => "Ciphers",
            Self::ProtectedFrames => "Protected Management Frames",
            Self::Wps => "WPS",
            Self::DeviceName => "WPS Device Name",
            Self::Country => "Country",
            Self::Rates => "Basic (*) and Supported Rates",
            Self::LegacyRates => "802.11b Rates",
            Self::BeaconInterval => "Beacon Interval",
            Self::DtimPeriod => "DTIM Period",
            Self::RoamingK => "802.11k",
            Self::RoamingV => "802.11v",
            Self::RoamingR => "802.11r",
            Self::MobilityDomain => "Mobility Domain",
            Self::BssColor => "BSS Color",
            Self::MultiLinkDevice => "Multi-Link Device",
            Self::Hidden => "Hidden",
            Self::Connected => "Connected",
            Self::Own => "My Network",
            Self::Status => "Status",
            Self::FirstSeen => "First Seen",
        }
    }

    pub fn unit(self) -> Option<&'static str> {
        Some(match self {
            Self::Signal | Self::Noise => "dBm",
            Self::Snr => "dB",
            Self::Width | Self::Frequency | Self::CenterFrequency => "MHz",
            Self::MaxRate | Self::Rates => "Mbit/s",
            Self::ChannelUse => "%",
            // 1.024 ms
            Self::BeaconInterval => "TU",
            _ => return None,
        })
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Signal
            | Self::Channel
            | Self::Width
            | Self::MaxRate
            | Self::ChannelUse
            | Self::Stations
            | Self::Noise
            | Self::Snr
            | Self::Streams
            | Self::Frequency
            | Self::CenterFrequency
            | Self::BeaconInterval
            | Self::DtimPeriod
            | Self::BssColor => Kind::Number,
            Self::Band
            | Self::Generation
            | Self::SecurityClass
            | Self::ProtectedFrames
            | Self::Status => Kind::Choice,
            Self::Wps
            | Self::LegacyRates
            | Self::RoamingK
            | Self::RoamingV
            | Self::RoamingR
            | Self::Hidden
            | Self::Connected
            | Self::Own => Kind::Flag,
            Self::LastSeen | Self::FirstSeen => Kind::Time,
            Self::Name
            | Self::Bssid
            | Self::Vendor
            | Self::Security
            | Self::KeyManagement
            | Self::Ciphers
            | Self::ApName
            | Self::DeviceName
            | Self::Country
            | Self::Rates
            | Self::MobilityDomain
            | Self::MultiLinkDevice => Kind::Text,
        }
    }

    /// All values of a [`Kind::Choice`], in a sensible order.
    pub fn choices(self) -> Vec<String> {
        match self {
            Self::Band => [Band::Ghz2, Band::Ghz5, Band::Ghz6]
                .map(|b| b.to_string())
                .into(),
            Self::Generation => [
                Generation::Wifi7,
                Generation::Wifi6E,
                Generation::Wifi6,
                Generation::Wifi5,
                Generation::Wifi4,
                Generation::G,
                Generation::A,
                Generation::B,
            ]
            .map(|g| g.to_string())
            .into(),
            Self::SecurityClass => SecurityClass::ALL.map(|c| c.to_string()).into(),
            Self::ProtectedFrames => [Pmf::Required, Pmf::Capable, Pmf::No]
                .map(|p| pmf(p).to_owned())
                .into(),
            Self::Status => [State::Active, State::Stale]
                .map(|s| status(s).to_owned())
                .into(),
            _ => Vec::new(),
        }
    }

    /// `None` if it is not reported. `offset_db` is the antenna offset, so
    /// that filters work on the signal that is shown.
    pub fn value(self, row: &Row, offset_db: f64) -> Option<Value> {
        let text = |value: Option<String>| value.map(Value::Text);
        let number = |value: Option<f64>| value.map(Value::Number);
        let flag = |value: Option<bool>| value.map(Value::Flag);
        match self {
            Self::Name => text(row.has_name().then(|| {
                row.ssid
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default()
            })),
            Self::Bssid => text(Some(row.bssid.to_string())),
            Self::Vendor => text(row.vendor.map(str::to_owned)),
            Self::Signal => number(row.dbm().map(|dbm| dbm + offset_db)),
            Self::Channel => number(row.channel_number().map(f64::from)),
            Self::Width => number(row.channel.map(|c| c.width.mhz().into())),
            Self::Band => text(row.band().map(|b| b.to_string())),
            Self::Security => text(Some(row.security.clone())),
            Self::Generation => text(row.generation.map(|g| g.to_string())),
            Self::MaxRate => number(row.max_rate_mbps),
            Self::LastSeen => Some(Value::Time(row.last_seen)),
            Self::ChannelUse => number(row.utilization.map(|u| f64::from(u) / 2.55)),
            Self::Stations => number(row.stations.map(f64::from)),
            Self::Noise => number(row.noise_dbm.map(f64::from)),
            // An antenna changes signal and noise alike.
            Self::Snr => number(row.snr_db),
            Self::Streams => number(row.streams.map(f64::from)),
            Self::Frequency => number(row.primary_mhz.map(f64::from)),
            Self::CenterFrequency => number(row.channel.map(|c| c.center_mhz.into())),
            Self::SecurityClass => text(Some(row.security_class.to_string())),
            Self::KeyManagement => text(row.key_management.clone()),
            Self::Ciphers => text(row.ciphers.clone()),
            Self::ProtectedFrames => text(row.pmf.map(|p| pmf(p).to_owned())),
            Self::Wps => flag(row.wps),
            Self::ApName => text(row.ap_name.clone()),
            Self::DeviceName => text(row.device_name.clone()),
            Self::Country => text(row.country.clone()),
            Self::Rates => text(row.rates.clone()),
            Self::LegacyRates => flag(row.has_80211b_rates),
            Self::BeaconInterval => number(row.beacon_interval_tu.map(f64::from)),
            Self::DtimPeriod => number(row.dtim_period.map(f64::from)),
            Self::RoamingK => flag(row.roaming_k),
            Self::RoamingV => flag(row.roaming_v),
            Self::RoamingR => flag(row.roaming_r),
            Self::MobilityDomain => text(row.mobility_domain.map(|d| format!("{d:04x}"))),
            Self::BssColor => number(row.bss_color.map(f64::from)),
            Self::MultiLinkDevice => text(row.multi_link_device.map(|b| b.to_string())),
            Self::Hidden => flag(Some(row.is_hidden)),
            Self::Connected => flag(Some(row.associated)),
            Self::Own => flag(Some(row.is_own)),
            Self::Status => text(Some(status(row.state).to_owned())),
            Self::FirstSeen => Some(Value::Time(row.first_seen)),
        }
    }

    /// The order for sorting. Values that are not reported count as the
    /// smallest.
    pub fn compare(self, a: &Row, b: &Row) -> Ordering {
        match self {
            Self::Name => {
                // Networks with a name come first.
                let key = |row: &Row| (!row.has_name(), normalize(&row.name()));
                key(a).cmp(&key(b))
            }
            Self::Signal => {
                let unitless = |row: &Row| match row.signal {
                    Some(Signal::Unitless(value)) => Some(value),
                    _ => None,
                };
                self.compare_values(a, b)
                    .then_with(|| unitless(a).cmp(&unitless(b)))
            }
            // Channel numbers repeat between bands.
            Self::Channel => self
                .compare_values(a, b)
                .then_with(|| a.primary_mhz.cmp(&b.primary_mhz)),
            Self::Band => a.band().cmp(&b.band()),
            Self::Generation => a.generation.cmp(&b.generation),
            _ => self.compare_values(a, b),
        }
    }

    fn compare_values(self, a: &Row, b: &Row) -> Ordering {
        match (self.value(a, 0.0), self.value(b, 0.0)) {
            (Some(Value::Text(a)), Some(Value::Text(b))) => normalize(&a).cmp(&normalize(&b)),
            (Some(Value::Number(a)), Some(Value::Number(b))) => a.total_cmp(&b),
            (Some(Value::Flag(a)), Some(Value::Flag(b))) => a.cmp(&b),
            (Some(Value::Time(a)), Some(Value::Time(b))) => a.cmp(&b),
            (a, b) => a.is_some().cmp(&b.is_some()),
        }
    }
}

fn pmf(pmf: Pmf) -> &'static str {
    match pmf {
        Pmf::No => "No",
        Pmf::Capable => "Capable",
        Pmf::Required => "Required",
    }
}

fn status(state: State) -> &'static str {
    match state {
        State::Active => "Active",
        State::Stale => "Not heard lately",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::{from_elements, row};
    use std::collections::BTreeSet;

    #[test]
    fn every_field_is_listed_once() {
        assert_eq!(BTreeSet::from(Field::ALL).len(), Field::ALL.len());
        let titles: BTreeSet<_> = Field::ALL.map(Field::title).into();
        assert_eq!(titles.len(), Field::ALL.len());
        assert_eq!(Field::ALL.last(), Some(&Field::FirstSeen), "the last one");
        assert_eq!(Field::ALL[Field::DEFAULT_COLUMNS - 1], Field::LastSeen);
    }

    #[test]
    fn values_have_the_stated_kind() {
        let mut full = row(1, "Home", -50);
        full.noise_dbm = Some(-90);
        full.snr_db = Some(40.0);
        full.utilization = Some(255);
        full.stations = Some(1);
        full.country = Some("CH".into());
        full.ap_name = Some("Hall 2".into());
        full.wps = Some(true);
        full.pmf = Some(Pmf::Capable);
        full.mobility_domain = Some(0xab);
        for field in Field::ALL {
            let Some(value) = field.value(&full, 0.0) else {
                continue;
            };
            let fits = match field.kind() {
                Kind::Text => matches!(value, Value::Text(_)),
                Kind::Choice => {
                    matches!(&value, Value::Text(t) if field.choices().contains(t))
                }
                Kind::Number => matches!(value, Value::Number(_)),
                Kind::Flag => matches!(value, Value::Flag(_)),
                Kind::Time => matches!(value, Value::Time(_)),
            };
            assert!(fits, "{field:?} {value:?}");
            assert_eq!(field.choices().is_empty(), field.kind() != Kind::Choice);
        }
        let of = |field: Field| field.value(&full, 3.0);
        assert_eq!(of(Field::Signal), Some(Value::Number(-47.0)));
        assert_eq!(of(Field::Snr), Some(Value::Number(40.0)));
        assert_eq!(of(Field::ChannelUse), Some(Value::Number(100.0)));
        assert_eq!(of(Field::MobilityDomain), Some(Value::Text("00ab".into())));
    }

    #[test]
    fn missing_values_are_none() {
        let mut row = from_elements(1, -50, b"");
        row.signal = Some(Signal::Unitless(70));
        row.primary_mhz = None;
        for field in [
            Field::Name,
            Field::Signal,
            Field::Channel,
            Field::Band,
            Field::ApName,
            Field::ChannelUse,
            Field::Noise,
            Field::Snr,
            Field::Wps,
        ] {
            assert_eq!(field.value(&row, 0.0), None, "{field:?}");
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
        let sorted = |field: Field| {
            let mut rows = [&strong, &unitless, &silent, &weak];
            rows.sort_by(|a, b| field.compare(a, b));
            rows.map(|r| r.bssid.0[5])
        };
        assert_eq!(sorted(Field::Signal), [4, 3, 2, 1]);
        assert_eq!(sorted(Field::Name), [2, 1, 4, 3]);
        assert_eq!(sorted(Field::Bssid), [1, 2, 3, 4]);
    }

    #[test]
    fn generations_are_ordered_by_age() {
        let mut old = row(1, "a", -50);
        old.generation = Some(Generation::G);
        let new = row(2, "b", -50);
        assert_eq!(Field::Generation.compare(&old, &new), Ordering::Less);
    }
}
