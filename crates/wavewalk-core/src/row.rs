// SPDX-License-Identifier: GPL-3.0-or-later

//! What tables, filters and exports need of a network, as plain values.

use std::{fmt, time::SystemTime};

use wavewalk_ie::{
    Band, Channel, Data, Element, Generation, MultiLinkKind, Pmf, Rate, Security, SecurityMode,
    Ssid, channel_number, printable,
};

use crate::{Bssid, Network, Signal, State, utilization::beacon_airtime};

/// A rough order of security settings, for quick filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SecurityClass {
    /// WPA3 is offered, maybe next to WPA2.
    Wpa3,
    Wpa2Only,
    /// Encrypted without a password (OWE). This does not count as open.
    EnhancedOpen,
    /// Open, WEP, WPA or TKIP.
    OpenOrOutdated,
    Other,
    Unknown,
}

impl SecurityClass {
    pub const ALL: [Self; 6] = [
        Self::Wpa3,
        Self::Wpa2Only,
        Self::EnhancedOpen,
        Self::OpenOrOutdated,
        Self::Other,
        Self::Unknown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Wpa3 => "WPA3",
            Self::Wpa2Only => "WPA2 only",
            Self::EnhancedOpen => "Enhanced Open",
            Self::OpenOrOutdated => "Open or outdated",
            Self::Other => "Other",
            Self::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for SecurityClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

impl From<&Security> for SecurityClass {
    fn from(security: &Security) -> Self {
        match security.mode {
            _ if security.tkip => Self::OpenOrOutdated,
            SecurityMode::Open | SecurityMode::Wep | SecurityMode::Wpa { wpa1: true, .. } => {
                Self::OpenOrOutdated
            }
            SecurityMode::Wpa { wpa3: true, .. } => Self::Wpa3,
            SecurityMode::Wpa { .. } => Self::Wpa2Only,
            SecurityMode::EnhancedOpen { .. } => Self::EnhancedOpen,
            SecurityMode::Other => Self::Other,
            SecurityMode::Unknown => Self::Unknown,
        }
    }
}

/// A copy of what is shown, without elements and history, so that it can be
/// sent to the interface thread. Texts from the air are safe to display, but
/// must not be read as markup.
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
    pub security_class: SecurityClass,
    /// The outdated TKIP cipher is in use.
    pub has_tkip: bool,
    pub generation: Option<Generation>,
    pub max_rate_mbps: Option<f64>,
    pub first_seen: SystemTime,
    pub last_seen: SystemTime,
    pub state: State,

    pub noise_dbm: Option<i8>,
    pub snr_db: Option<f64>,
    /// Reported by the access point, as `value / 255`.
    pub utilization: Option<u8>,
    pub stations: Option<u16>,
    pub streams: Option<u8>,
    pub beacon_interval_tu: Option<u16>,
    pub dtim_period: Option<u8>,
    pub country: Option<String>,
    pub rates: Option<String>,
    pub has_80211b_rates: Option<bool>,
    pub ciphers: Option<String>,
    pub key_management: Option<String>,
    pub pmf: Option<Pmf>,
    pub wps: Option<bool>,
    pub device_name: Option<String>,
    /// The name that the access point has in its network. Not from WPS.
    pub ap_name: Option<String>,
    pub roaming_k: Option<bool>,
    pub roaming_v: Option<bool>,
    pub roaming_r: Option<bool>,
    pub mobility_domain: Option<u16>,
    pub bss_color: Option<u8>,
    /// The address of the Wi-Fi 7 device that this radio belongs to.
    pub multi_link_device: Option<Bssid>,
    /// The estimated share of time for its beacons, from 0 to 1.
    pub beacon_airtime: Option<f64>,
    /// Networks that this one says are in the same device.
    pub relatives: Vec<Bssid>,
    /// The user has marked it as their own. Not known here, so whoever shows
    /// the row sets it.
    pub is_own: bool,
}

impl From<&Network> for Row {
    fn from(network: &Network) -> Self {
        let summary = &network.summary;
        let elements = &network.elements;
        // Without any element, nothing can be said about what is missing.
        let flag = |value: bool| (!elements.is_empty()).then_some(value);
        let load = find(elements, |d| match d {
            Data::BssLoad(load) => Some(load),
            _ => None,
        });
        let rsn = find(elements, |d| match d {
            Data::Rsn(rsn) => Some(rsn),
            _ => None,
        })
        .or_else(|| {
            find(elements, |d| match d {
                Data::Wpa(wpa) => Some(wpa),
                _ => None,
            })
        });
        let wps = find(elements, |d| match d {
            Data::Wps(wps) => Some(wps),
            _ => None,
        });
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
            security_class: (&summary.security).into(),
            has_tkip: summary.security.tkip,
            generation: summary.generation,
            max_rate_mbps: summary.max_rate_mbps,
            first_seen: network.first_seen,
            last_seen: network.last_seen,
            state: network.state,

            noise_dbm: network.noise_dbm,
            snr_db: network.snr_db(),
            utilization: load.map(|l| l.utilization),
            stations: load.map(|l| l.stations),
            streams: summary.streams,
            beacon_interval_tu: network.beacon_interval_tu,
            dtim_period: find(elements, |d| match d {
                Data::Tim(tim) => Some(tim.dtim_period),
                _ => None,
            }),
            country: find(elements, |d| match d {
                Data::Country(country) => Some(printable(&country.code)),
                _ => None,
            }),
            rates: rates(elements),
            has_80211b_rates: flag(summary.has_80211b_rates),
            ciphers: rsn.and_then(|r| {
                names(r.pairwise_ciphers.iter().map(|c| {
                    let suite = c.0;
                    (c.name(), suite.oui, suite.kind)
                }))
            }),
            key_management: rsn.and_then(|r| {
                names(r.akms.iter().map(|a| {
                    let suite = a.0;
                    (a.name(), suite.oui, suite.kind)
                }))
            }),
            pmf: flag(true).map(|_| summary.security.pmf),
            wps: flag(wps.is_some()),
            device_name: wps
                .and_then(|w| w.device_name.as_deref().or(w.model_name.as_deref()))
                .filter(|name| !name.trim().is_empty())
                .map(|name| printable(name.as_bytes())),
            ap_name: find(elements, |d| match d {
                Data::ApName(name) => name.text(),
                _ => None,
            }),
            roaming_k: flag(summary.roaming_k),
            roaming_v: flag(summary.roaming_v),
            roaming_r: flag(summary.roaming_r),
            mobility_domain: find(elements, |d| match d {
                Data::MobilityDomain(domain) => Some(domain.id),
                _ => None,
            }),
            bss_color: find(elements, |d| match d {
                Data::HeOperation(operation) => operation.bss_color,
                _ => None,
            }),
            multi_link_device: find(elements, |d| match d {
                Data::MultiLink(link) if link.kind == MultiLinkKind::Basic => link.mld_address,
                _ => None,
            })
            .map(Bssid),
            beacon_airtime: beacon_airtime(
                network
                    .beacon_elements
                    .as_ref()
                    .map_or_else(|| elements.iter().map(|e| e.raw.len()).sum(), Vec::len),
                elements,
                network.frequency_mhz.and_then(Band::from_frequency),
                network.beacon_interval_tu,
            ),
            relatives: relatives(elements),
            is_own: false,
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
            || self.ap_name.as_deref().is_some_and(is_in)
            || bssid.contains(query)
            || bssid.replace(':', "-").contains(query)
            || query.len() >= 4 && bssid.replace(':', "").contains(query)
    }
}

/// Makes texts comparable for searching.
pub fn normalize(text: &str) -> String {
    text.trim().to_lowercase()
}

/// The first match counts, should an element appear twice.
fn find<'a, T>(elements: &'a [Element], pick: impl Fn(&'a Data) -> Option<T>) -> Option<T> {
    elements.iter().find_map(|e| pick(&e.data))
}

fn names(suites: impl Iterator<Item = (Option<&'static str>, [u8; 3], u8)>) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for (name, [a, b, c], kind) in suites {
        let name = name.map_or_else(|| format!("{a:02x}-{b:02x}-{c:02x}:{kind}"), str::to_owned);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// In Mbit/s. A star marks those that clients must support.
fn rates(elements: &[Element]) -> Option<String> {
    let rates: Vec<_> = elements
        .iter()
        .filter_map(|e| match &e.data {
            Data::Rates(rates) | Data::ExtendedRates(rates) => Some(rates),
            _ => None,
        })
        .flatten()
        .filter_map(|rate| match rate {
            Rate::Legacy { half_mbps, basic } => {
                let star = if *basic { "*" } else { "" };
                Some(format!("{}{star}", f64::from(*half_mbps) / 2.0))
            }
            Rate::Requires(_) => None,
        })
        .collect();
    (!rates.is_empty()).then(|| rates.join(" "))
}

fn relatives(elements: &[Element]) -> Vec<Bssid> {
    let mut found = Vec::new();
    for element in elements {
        match &element.data {
            Data::ReducedNeighborReport(report) => found.extend(
                report
                    .0
                    .iter()
                    .flat_map(|channel| &channel.neighbors)
                    // Device 0 is the one that the sender belongs to.
                    .filter(|n| n.colocated() == Some(true) || n.mld_id == Some(0))
                    .filter_map(|n| n.bssid),
            ),
            Data::OweTransition(twin) => found.push(twin.bssid),
            _ => {}
        }
    }
    found.sort_unstable();
    found.dedup();
    found.into_iter().map(Bssid).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{ElementsFrom, Limits, NetworkList, Observation, Snapshot};
    use wavewalk_ie::Width;

    /// A typical network.
    pub fn row(last_byte: u8, name: &str, dbm: i32) -> Row {
        Row {
            vendor: Some("Alpnet"),
            is_hidden: name.is_empty(),
            security: "WPA2 Personal".into(),
            security_class: SecurityClass::Wpa2Only,
            generation: Some(Generation::Wifi5),
            max_rate_mbps: Some(866.7),
            channel: Some(Channel {
                primary_mhz: 5180,
                width: Width::Mhz80,
                center_mhz: 5210,
                second_center_mhz: None,
                disabled_subchannels: 0,
            }),
            ssid: Ssid::new(name.as_bytes()),
            ..from_elements(last_byte, dbm, &[])
        }
    }

    /// Decoded for real.
    pub fn from_elements(last_byte: u8, dbm: i32, elements: &[u8]) -> Row {
        let bssid = Bssid([0x02, 0, 0x5e, 0, 0xab, last_byte]);
        let mut list = NetworkList::new(Limits::file());
        list.update(Snapshot {
            taken_at: SystemTime::UNIX_EPOCH,
            observations: vec![Observation {
                bssid,
                frequency_mhz: Some(5180),
                signal: Some(Signal::Mbm(dbm * 100)),
                noise_dbm: None,
                seen_at: None,
                associated: false,
                beacon_interval_tu: Some(100),
                capability: Some(0x11),
                elements: elements.to_vec(),
                elements_from: ElementsFrom::Beacon,
                beacon_elements: None,
            }],
            surveys: Vec::new(),
            skipped: 0,
        });
        list.get(bssid).unwrap().into()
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
    fn search() {
        let row = row(1, "Café <b>Nord", -48);
        for query in [
            "café", "<b>", "ALPNET", "5e:00", "5E-00", "02005e", " nord ",
        ] {
            assert!(row.matches(&normalize(query)), "{query}");
        }
        for query in ["south", "0200ff", "005", "hall"] {
            assert!(!row.matches(&normalize(query)), "{query}");
        }
        let named = Row {
            ap_name: Some("Hall 2".into()),
            ..row
        };
        assert!(named.matches("hall"));
    }

    #[test]
    fn decoded_values() {
        let row = from_elements(
            1,
            -50,
            b"\x00\x01x\x01\x03\x82\x0b\x6c\x05\x04\x00\x03\x00\x00\x07\x06CH \x01\x0d\x14\
              \x0b\x05\x07\x00\x80\x00\x00\x36\x03\x34\x12\x00\
              \x30\x14\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x02\x80\x00",
        );
        assert_eq!((row.utilization, row.stations), (Some(128), Some(7)));
        assert_eq!(row.dtim_period, Some(3));
        assert_eq!(row.country.as_deref(), Some("CH"));
        assert_eq!(row.rates.as_deref(), Some("1* 5.5 54"));
        assert_eq!(row.has_80211b_rates, Some(true));
        assert_eq!(row.ciphers.as_deref(), Some("CCMP-128"));
        assert_eq!(row.key_management.as_deref(), Some("PSK"));
        assert_eq!(row.pmf, Some(Pmf::Capable));
        assert_eq!((row.roaming_r, row.roaming_k), (Some(true), Some(false)));
        assert_eq!(row.mobility_domain, Some(0x1234));
        assert_eq!(row.wps, Some(false));
        assert_eq!(row.security_class, SecurityClass::Wpa2Only);
    }

    #[test]
    fn ap_names_are_not_wps_device_names() {
        let row = from_elements(1, -50, b"\x00\x01x\xdd\x0a\x5c\x5b\x35\x01Hall 2");
        assert_eq!(row.ap_name.as_deref(), Some("Hall 2"));
        assert_eq!(row.device_name, None);
        // The first one is empty.
        let row = from_elements(
            1,
            -50,
            b"\xdd\x04\x5c\x5b\x35\x01\xdd\x0a\x00\x13\x92\x03Hall 3",
        );
        assert_eq!(row.ap_name.as_deref(), Some("Hall 3"));
    }

    #[test]
    fn nothing_received_means_nothing_known() {
        let row = from_elements(1, -50, b"");
        assert_eq!((row.utilization, row.stations), (None, None));
        assert_eq!((row.wps, row.roaming_v, row.pmf), (None, None, None));
        assert_eq!((row.ciphers, row.rates, row.country), (None, None, None));
        assert_eq!((row.ap_name, row.device_name), (None, None));
    }

    #[test]
    fn texts_from_strangers_are_made_printable() {
        let row = from_elements(1, -50, b"\x07\x06\x1b[ \x01\x0d\x14");
        assert_eq!(row.country.as_deref(), Some("\\x1b["));
    }

    #[test]
    fn security_classes() {
        let of = |mode, tkip| {
            SecurityClass::from(&Security {
                mode,
                tkip,
                pmf: Pmf::No,
                has_owe_twin: false,
            })
        };
        let wpa = |wpa1, wpa2, wpa3| SecurityMode::Wpa {
            wpa1,
            wpa2,
            wpa3,
            auth: wavewalk_ie::Auth::Personal,
        };
        use SecurityClass::*;
        assert_eq!(of(SecurityMode::Open, false), OpenOrOutdated);
        assert_eq!(of(SecurityMode::Wep, false), OpenOrOutdated);
        assert_eq!(of(wpa(true, true, false), false), OpenOrOutdated);
        assert_eq!(of(wpa(false, true, false), true), OpenOrOutdated);
        assert_eq!(of(wpa(false, true, false), false), Wpa2Only);
        assert_eq!(of(wpa(false, true, true), false), Wpa3);
        let owe = SecurityMode::EnhancedOpen { transition: true };
        assert_eq!(of(owe, false), EnhancedOpen);
        assert_eq!(of(SecurityMode::Unknown, false), Unknown);
    }
}
