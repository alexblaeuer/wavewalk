// SPDX-License-Identifier: GPL-3.0-or-later

//! The decoded fields of an element as text, for display.

use crate::{
    element::{Country, CountryBand, Data, Element, Rate},
    management::{MultiLink, MultiLinkKind, MultipleBssid, Neighbor, NeighborChannel},
    phy::{EhtCapabilities, He6GhzOperation, HeCapabilities, McsMap, SecondaryChannel, WidthInfo},
    security::{Pmf, Rsn, RsnExtension, Suite},
    ssid::{Ssid, printable},
    wps::Wps,
};

/// One decoded field. Texts from the air are safe to print, but must not be
/// read as markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub name: String,
    /// Empty if there are only parts.
    pub value: String,
    pub parts: Vec<Detail>,
}

fn field(name: &str, value: impl ToString) -> Detail {
    Detail {
        name: name.to_owned(),
        value: value.to_string(),
        parts: Vec::new(),
    }
}

fn flag(name: &str, value: bool) -> Detail {
    field(name, if value { "Yes" } else { "No" })
}

fn group(name: impl ToString, parts: Vec<Detail>) -> Detail {
    Detail {
        name: name.to_string(),
        value: String::new(),
        parts,
    }
}

impl Element {
    /// All decoded fields. Empty if the element is not decoded; the raw bytes
    /// are then all there is to show. `sender` is the BSSID that sent it.
    pub fn details(&self, sender: [u8; 6]) -> Vec<Detail> {
        match &self.data {
            Data::Ssid(ssid) => vec![
                field("Name", ssid),
                field("Length", format!("{} bytes", self.body().len())),
            ],
            Data::Rates(rates) | Data::ExtendedRates(rates) => self::rates(rates),
            Data::DsParameter { channel } => vec![field("Channel", channel)],
            Data::Tim(tim) => vec![
                field("DTIM period", format!("Every {} beacons", tim.dtim_period)),
                field("Beacons until the next DTIM", tim.dtim_count),
                flag("Group traffic is waiting", tim.multicast),
            ],
            Data::Country(country) => self::country(country),
            Data::BssLoad(load) => vec![
                field("Stations", load.stations),
                field(
                    "Channel use",
                    format!(
                        "{} / 255 = {:.0} %",
                        load.utilization,
                        f64::from(load.utilization) / 2.55
                    ),
                ),
                field(
                    "Free capacity for admission",
                    format!("{} × 32 µs per second", load.admission_capacity),
                ),
            ],
            Data::Rsn(rsn) | Data::RsnOverride(rsn) => self::rsn(rsn, true),
            Data::Wpa(wpa) => self::rsn(wpa, false),
            Data::RsnExtension(x) | Data::RsnExtensionOverride(x) => rsn_extension(x),
            Data::Wps(wps) => self::wps(wps),
            Data::OweTransition(twin) => vec![
                field("Name of the other network", &twin.ssid),
                field("BSSID of the other network", mac(twin.bssid)),
            ],
            Data::ApName(ap) => {
                let mut list = vec![field(
                    "AP name",
                    ap.text().unwrap_or_else(|| "(empty)".into()),
                )];
                list.extend(ap.clients.map(|n| field("Clients", n)));
                list
            }
            Data::HtCapabilities(ht) => vec![
                flag("40 MHz", ht.supports_40mhz()),
                flag("Short guard interval at 20 MHz", ht.short_gi_20()),
                flag("Short guard interval at 40 MHz", ht.short_gi_40()),
                field("Receive", mcs(&ht.mcs_map())),
            ],
            Data::HtOperation(ht) => {
                let mut list = vec![
                    field("Primary channel", ht.primary_channel),
                    field(
                        "Secondary channel",
                        match ht.secondary {
                            SecondaryChannel::None => "None",
                            SecondaryChannel::Above => "Above",
                            SecondaryChannel::Below => "Below",
                        },
                    ),
                    flag("Wider than 20 MHz allowed", ht.any_width),
                ];
                if ht.center_segment_2 != 0 {
                    list.push(field("Second center channel", ht.center_segment_2));
                }
                list
            }
            Data::VhtCapabilities(vht) => vec![
                flag("Short guard interval at 80 MHz", vht.short_gi_80()),
                flag("Short guard interval at 160 MHz", vht.short_gi_160()),
                flag("Beamforming to one client", vht.su_beamformer()),
                flag("Beamforming to several clients", vht.mu_beamformer()),
                field("Receive", mcs(&vht.rx)),
                field("Transmit", mcs(&vht.tx)),
            ],
            Data::VhtOperation(vht) => {
                let mut list = width(&vht.channel, vht_width(vht.channel.width));
                list.push(field("Required of clients", mcs(&vht.basic_mcs)));
                list
            }
            Data::HeCapabilities(he) => he_capabilities(he),
            Data::HeOperation(he) => {
                let mut list = vec![
                    field(
                        "BSS color",
                        he.bss_color
                            .map_or_else(|| "Switched off".into(), |c| c.to_string()),
                    ),
                    flag("Target wake time required", he.target_wake_time_required()),
                ];
                if let Some(channel) = &he.vht_channel {
                    list.push(group(
                        "5 GHz channel",
                        width(channel, vht_width(channel.width)),
                    ));
                }
                list.extend(he.six_ghz.as_ref().map(six_ghz));
                list
            }
            Data::He6GhzCapabilities(caps) => {
                vec![field("Capabilities", format!("0x{:04x}", caps.0))]
            }
            Data::EhtCapabilities(eht) => eht_capabilities(eht),
            Data::EhtOperation(eht) => {
                let mut list = match &eht.channel {
                    None => vec![field("Channel", "As in the older elements")],
                    Some(info) => width(
                        info,
                        match info.width {
                            0 => "20 MHz",
                            1 => "40 MHz",
                            2 => "80 MHz",
                            3 => "160 MHz",
                            4 => "320 MHz",
                            _ => "Unknown",
                        },
                    ),
                };
                if let Some(disabled) = eht.disabled_subchannels {
                    let parts = bits(&disabled.to_le_bytes());
                    list.push(field("20 MHz parts left out", parts));
                }
                list
            }
            Data::MultiLink(link) => multi_link(link),
            Data::MobilityDomain(domain) => vec![
                field("Mobility domain", format!("{:04x}", domain.id)),
                flag("Fast transition over the wire", domain.over_ds),
                flag("Resource requests", domain.resource_requests),
            ],
            Data::RmCapabilities(rm) => vec![
                flag("Neighbor report", rm.neighbor_report()),
                flag("Passive beacon measurement", rm.beacon_passive()),
                flag("Active beacon measurement", rm.beacon_active()),
                flag("Beacon table measurement", rm.beacon_table()),
                field("Set bits", bits(&rm.0)),
            ],
            Data::ExtendedCapabilities(caps) => vec![
                flag("BSS transition (802.11v)", caps.bss_transition()),
                flag("Multiple BSSID", caps.multiple_bssid()),
                flag("Name is UTF-8", caps.utf8_ssid()),
                field("Set bits", bits(&caps.0)),
            ],
            Data::ReducedNeighborReport(report) => report.0.iter().map(neighbor_channel).collect(),
            Data::MultipleBssid(multiple) => multiple_bssid(multiple, sender),
            Data::Vendor { oui, kind } => {
                let mut list = vec![field("Vendor number", hex(oui, "-"))];
                list.extend(kind.map(|k| field("Type", k)));
                list
            }
            Data::Unknown => Vec::new(),
            Data::Malformed => vec![field("Problem", "Malformed, only the raw bytes are shown")],
        }
    }

    /// The bytes after the header. Fragments keep theirs.
    fn body(&self) -> &[u8] {
        self.raw.get(2..).unwrap_or_default()
    }

    /// All bytes as received, header included.
    pub fn hex(&self) -> String {
        hex(&self.raw, " ").to_uppercase()
    }
}

fn hex(bytes: &[u8], separator: &str) -> String {
    let bytes: Vec<_> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    bytes.join(separator)
}

fn mac(address: [u8; 6]) -> String {
    hex(&address, ":")
}

/// The numbers of the bits that are set.
fn bits(bytes: &[u8]) -> String {
    let set: Vec<_> = (0usize..)
        .zip(bytes)
        .flat_map(|(at, byte)| {
            (0..8)
                .filter(move |bit| byte & (1 << bit) != 0)
                .map(move |bit| (at * 8 + bit).to_string())
        })
        .collect();
    if set.is_empty() {
        "None".into()
    } else {
        set.join(", ")
    }
}

/// For example `1 to 2 streams: MCS 0 to 11`.
fn mcs(map: &McsMap) -> String {
    let mut ranges: Vec<(u8, u8, u8)> = Vec::new();
    for (streams, highest) in (1u8..).zip(map.0) {
        let Some(highest) = highest else { continue };
        match ranges.last_mut() {
            Some(last) if last.1 + 1 == streams && last.2 == highest => last.1 = streams,
            _ => ranges.push((streams, streams, highest)),
        }
    }
    let texts: Vec<_> = ranges
        .into_iter()
        .map(|(from, to, highest)| match (from, to) {
            (1, 1) => format!("1 stream: MCS 0 to {highest}"),
            _ if from == to => format!("{from} streams: MCS 0 to {highest}"),
            _ => format!("{from} to {to} streams: MCS 0 to {highest}"),
        })
        .collect();
    if texts.is_empty() {
        "None".into()
    } else {
        texts.join("; ")
    }
}

fn rates(rates: &[Rate]) -> Vec<Detail> {
    let list = |wanted: bool| {
        let rates: Vec<_> = rates
            .iter()
            .filter_map(|rate| match rate {
                Rate::Legacy { half_mbps, basic } if *basic == wanted => {
                    Some((f64::from(*half_mbps) / 2.0).to_string())
                }
                _ => None,
            })
            .collect();
        match rates.as_slice() {
            [] => "None".to_owned(),
            rates => format!("{} Mbit/s", rates.join(", ")),
        }
    };
    let mut result = vec![
        field("Basic rates", list(true)),
        field("Other rates", list(false)),
    ];
    for rate in rates {
        if let Rate::Requires(selector) = rate {
            let what = match selector {
                127 => "Wi-Fi 4 (HT)".to_owned(),
                126 => "Wi-Fi 5 (VHT)".to_owned(),
                123 => "SAE hash-to-element".to_owned(),
                122 => "Wi-Fi 6 (HE)".to_owned(),
                other => format!("Feature {other}"),
            };
            result.push(field("Clients must support", what));
        }
    }
    result
}

fn country(country: &Country) -> Vec<Detail> {
    let mut list = vec![
        field("Country", printable(&country.code)),
        field(
            "Environment",
            match country.environment {
                b' ' => "Any".to_owned(),
                b'I' => "Indoor".to_owned(),
                b'O' => "Outdoor".to_owned(),
                other => format!("0x{other:02x}"),
            },
        ),
    ];
    list.extend(country.bands.iter().map(|band| match band {
        CountryBand::Channels {
            first,
            count,
            max_dbm,
        } => field(
            &format!("From channel {first}"),
            format!("{count} channels, up to {max_dbm} dBm"),
        ),
        CountryBand::Operating { class, .. } => field("Operating class", class),
    }));
    list
}

fn suite_name(name: Option<&'static str>, suite: Suite) -> String {
    name.map_or_else(
        || format!("Unknown ({}, type {})", hex(&suite.oui, "-"), suite.kind),
        str::to_owned,
    )
}

fn joined(names: Vec<String>) -> String {
    if names.is_empty() {
        "Not stated".into()
    } else {
        names.join(", ")
    }
}

/// Only the newer element tells about the protection of management frames.
fn rsn(rsn: &Rsn, has_pmf: bool) -> Vec<Detail> {
    let ciphers = rsn.pairwise_ciphers.iter();
    let akms = rsn.akms.iter();
    let mut list = vec![
        field("Version", rsn.version),
        field(
            "Group cipher",
            joined(
                rsn.group_cipher
                    .iter()
                    .map(|c| suite_name(c.name(), c.0))
                    .collect(),
            ),
        ),
        field(
            "Ciphers",
            joined(ciphers.map(|c| suite_name(c.name(), c.0)).collect()),
        ),
        field(
            "Key management",
            joined(akms.map(|a| suite_name(a.name(), a.0)).collect()),
        ),
    ];
    if has_pmf {
        list.push(field(
            "Protected management frames",
            match rsn.pmf() {
                Pmf::No => "No",
                Pmf::Capable => "Optional",
                Pmf::Required => "Required",
            },
        ));
    }
    if let Some(capabilities) = rsn.capabilities {
        list.push(field("Capabilities", format!("0x{capabilities:04x}")));
    }
    if let Some(cipher) = rsn.group_management_cipher {
        list.push(field(
            "Cipher for group management",
            suite_name(cipher.name(), cipher.0),
        ));
    }
    list
}

fn rsn_extension(x: &RsnExtension) -> Vec<Detail> {
    vec![
        flag("SAE hash-to-element", x.sae_hash_to_element()),
        flag("SAE public key", x.sae_pk()),
        flag("Protected target wake time", x.protected_twt()),
    ]
}

fn wps(wps: &Wps) -> Vec<Detail> {
    let mut list = Vec::new();
    list.extend(wps.state.map(|state| {
        field(
            "State",
            match state {
                1 => "Not configured".to_owned(),
                2 => "Configured".to_owned(),
                other => other.to_string(),
            },
        )
    }));
    for (name, text) in [
        ("Device name", &wps.device_name),
        ("Manufacturer", &wps.manufacturer),
        ("Model", &wps.model_name),
        ("Model number", &wps.model_number),
    ] {
        list.extend(text.as_ref().map(|t| field(name, printable(t.as_bytes()))));
    }
    list.extend(wps.locked.map(|locked| flag("Locked", locked)));
    list.extend(
        wps.config_methods
            .map(|m| field("Methods", format!("0x{m:04x}"))),
    );
    list.extend(
        wps.version2
            .map(|v| field("Version", format!("{}.{}", v >> 4, v & 0x0f))),
    );
    list
}

fn vht_width(width: u8) -> &'static str {
    match width {
        0 => "20 or 40 MHz",
        1 => "80 MHz or more",
        2 => "160 MHz (outdated form)",
        3 => "80+80 MHz (outdated form)",
        _ => "Unknown",
    }
}

fn width(info: &WidthInfo, name: &str) -> Vec<Detail> {
    vec![
        field("Width", name),
        field("Center channel", info.center_segment_0),
        field("Second center channel", info.center_segment_1),
    ]
}

fn he_capabilities(he: &HeCapabilities) -> Vec<Detail> {
    let mut list = vec![
        flag("40 MHz in 2.4 GHz", he.supports_40mhz_in_2ghz()),
        flag("40 and 80 MHz in 5 and 6 GHz", he.supports_80mhz()),
        flag("160 MHz", he.supports_160mhz()),
        flag("Target wake time", he.target_wake_time()),
        flag("Beamforming to one client", he.su_beamformer()),
        flag("Beamforming to several clients", he.mu_beamformer()),
    ];
    let maps = [
        ("Up to 80 MHz", Some((he.rx_80, he.tx_80))),
        ("At 160 MHz", he.mcs_160),
        ("At 80+80 MHz", he.mcs_80_80),
    ];
    list.extend(maps.into_iter().filter_map(|(name, maps)| {
        let (rx, tx) = maps?;
        let parts = vec![field("Receive", mcs(&rx)), field("Transmit", mcs(&tx))];
        Some(group(name, parts))
    }));
    list
}

fn six_ghz(six: &He6GhzOperation) -> Detail {
    let name = match six.channel.width {
        0 => "20 MHz",
        1 => "40 MHz",
        2 => "80 MHz",
        _ => "160 or 80+80 MHz",
    };
    let mut parts = vec![field("Primary channel", six.primary_channel)];
    parts.extend(width(&six.channel, name));
    parts.push(field(
        "Power rules",
        match six.regulatory {
            0 => "Indoor".to_owned(),
            1 => "Standard power".to_owned(),
            2 => "Very low power".to_owned(),
            other => format!("Type {other}"),
        },
    ));
    parts.push(field(
        "Lowest rate",
        format!("{} Mbit/s", six.minimum_rate_mbps),
    ));
    parts.push(flag("Beacon is duplicated", six.duplicate_beacon));
    group("6 GHz channel", parts)
}

fn eht_capabilities(eht: &EhtCapabilities) -> Vec<Detail> {
    vec![
        flag("320 MHz in 6 GHz", eht.supports_320mhz()),
        field("MAC capabilities", hex(&eht.mac, " ")),
        field("Radio capabilities", hex(&eht.phy, " ")),
        field("Streams and MCS", hex(&eht.mcs_and_later, " ")),
    ]
}

fn multi_link(link: &MultiLink) -> Vec<Detail> {
    let mut list = vec![field(
        "Type",
        match link.kind {
            MultiLinkKind::Basic => "Basic".to_owned(),
            MultiLinkKind::Other(kind) => format!("{kind}, not decoded"),
        },
    )];
    list.extend(link.mld_address.map(|a| field("Device address", mac(a))));
    list.extend(link.link_id.map(|id| field("This link", id)));
    list.extend(
        link.max_simultaneous_links
            .map(|n| field("Links at the same time", n)),
    );
    list.extend(link.emlsr.map(|on| flag("EMLSR", on)));
    list.extend(link.links.iter().map(|other| {
        let mut parts = vec![flag("Complete", other.complete)];
        parts.extend(other.address.map(|a| field("Address", mac(a))));
        group(format!("Link {}", other.link_id), parts)
    }));
    list
}

fn neighbor_channel(channel: &NeighborChannel) -> Detail {
    let mut parts = vec![field("Operating class", channel.operating_class)];
    parts.extend(
        (1..)
            .zip(&channel.neighbors)
            .map(|(n, neighbor)| group(format!("Neighbor {n}"), self::neighbor(neighbor))),
    );
    group(format!("Channel {}", channel.channel), parts)
}

fn neighbor(neighbor: &Neighbor) -> Vec<Detail> {
    let mut list = Vec::new();
    list.extend(neighbor.bssid.map(|b| field("BSSID", mac(b))));
    list.extend(
        neighbor
            .short_ssid
            .map(|s| field("Short name (checksum)", format!("{s:08x}"))),
    );
    list.extend(neighbor.same_ssid().map(|s| flag("Same name", s)));
    list.extend(neighbor.colocated().map(|c| flag("In the same device", c)));
    list.extend(neighbor.mld_id.map(|id| field("Multi-Link device", id)));
    list.extend(neighbor.link_id.map(|id| field("Link", id)));
    if list.is_empty() {
        list.push(field("Content", "Nothing that identifies it"));
    }
    list
}

fn multiple_bssid(multiple: &MultipleBssid, sender: [u8; 6]) -> Vec<Detail> {
    let mut list = vec![field(
        "Networks at most",
        2u32.checked_pow(multiple.max_indicator.into())
            .map_or_else(|| "Not valid".into(), |n| n.to_string()),
    )];
    list.extend((1..).zip(&multiple.networks).map(|(n, network)| {
        let name = network.ssid.as_ref().map(Ssid::to_string);
        let mut parts = vec![field("Name", name.unwrap_or_else(|| "Not stated".into()))];
        let bssid = network.index.and_then(|i| multiple.bssid(sender, i));
        parts.extend(bssid.map(|b| field("BSSID", mac(b))));
        parts.extend(
            network
                .capability
                .map(|c| field("Capabilities", format!("0x{c:04x}"))),
        );
        parts.push(field("Elements", hex(&network.elements, " ")));
        group(format!("Network {n}"), parts)
    }));
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;

    const SENDER: [u8; 6] = [2, 0, 0, 0, 0, 0x10];

    /// One line per field, indented.
    fn text(bytes: &[u8]) -> String {
        fn add(out: &mut String, list: &[Detail], depth: usize) {
            for d in list {
                *out += &format!("{}{}: {}\n", " ".repeat(depth), d.name, d.value);
                add(out, &d.parts, depth + 1);
            }
        }
        let mut out = String::new();
        for element in decode(bytes) {
            add(&mut out, &element.details(SENDER), 0);
        }
        out
    }

    #[test]
    fn simple_elements() {
        assert_eq!(text(b"\x00\x04Home"), "Name: Home\nLength: 4 bytes\n");
        assert_eq!(
            text(&[11, 5, 9, 0, 46, 0, 0]),
            "Stations: 9\nChannel use: 46 / 255 = 18 %\n\
             Free capacity for admission: 0 × 32 µs per second\n"
        );
        assert_eq!(
            text(&[1, 3, 0x82, 0x0b, 0xff]),
            "Basic rates: 1 Mbit/s\nOther rates: 5.5 Mbit/s\n\
             Clients must support: Wi-Fi 4 (HT)\n"
        );
    }

    #[test]
    fn security() {
        let rsn = b"\x30\x18\x01\x00\x00\x0f\xac\x04\x01\x00\x00\x0f\xac\x04\x02\x00\x00\x0f\xac\x02\x01\x02\x03\x09\x80\x00";
        let text = text(rsn);
        assert!(text.contains("Ciphers: CCMP-128\n"), "{text}");
        assert!(
            text.contains("Key management: PSK, Unknown (01-02-03, type 9)\n"),
            "{text}"
        );
        assert!(text.contains("Protected management frames: Optional\n"));
    }

    #[test]
    fn nested_parts() {
        let text = text(b"\x47\x13\x03\x00\x10\x53\x02\x01\x04\x00\x05Guest\x55\x03\x02\x01\x00");
        assert!(
            text.contains("Network 1: \n Name: Guest\n BSSID: 02:00:00:00:00:12\n"),
            "{text}"
        );
    }

    #[test]
    fn what_is_not_decoded_is_still_shown_as_hex() {
        let unknown = decode(&[200, 2, 0xab, 1]).remove(0);
        assert_eq!(unknown.details(SENDER), []);
        assert_eq!(unknown.hex(), "C8 02 AB 01");
        let damaged = decode(&[11, 9, 1]).remove(0);
        assert_eq!(damaged.hex(), "0B 09 01");
        assert!(damaged.details(SENDER)[0].value.contains("Malformed"));
    }

    #[test]
    fn streams_with_the_same_mcs_are_joined() {
        let mut map = McsMap::default();
        assert_eq!(mcs(&map), "None");
        map.0[..3].copy_from_slice(&[Some(9), Some(9), Some(7)]);
        assert_eq!(
            mcs(&map),
            "1 to 2 streams: MCS 0 to 9; 3 streams: MCS 0 to 7"
        );
    }
}
