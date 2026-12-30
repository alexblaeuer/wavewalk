// SPDX-License-Identifier: GPL-3.0-or-later

//! Splits raw bytes into elements and decodes each one.

use crate::{
    ap_name::ApName,
    management::{
        ExtendedCapabilities, MobilityDomain, MultiLink, MultipleBssid, ReducedNeighborReport,
        RmCapabilities,
    },
    phy::{
        EhtCapabilities, EhtOperation, He6GhzCapabilities, HeCapabilities, HeOperation,
        HtCapabilities, HtOperation, VhtCapabilities, VhtOperation,
    },
    reader::Reader,
    security::{OweTransition, Rsn, RsnExtension},
    ssid::Ssid,
    wps::Wps,
};

const EXTENSION: u8 = 255;
const FRAGMENT: u8 = 242;
const VENDOR: u8 = 221;

const OUI_MICROSOFT: [u8; 3] = [0x00, 0x50, 0xf2];
const OUI_WFA: [u8; 3] = [0x50, 0x6f, 0x9a];

/// One element. The raw bytes are always kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// The bytes as received, with the header and any fragments.
    pub raw: Vec<u8>,
    pub id: u8,
    /// Set when `id` is 255.
    pub extension_id: Option<u8>,
    pub data: Data,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Data {
    Ssid(Ssid),
    Rates(Vec<Rate>),
    ExtendedRates(Vec<Rate>),
    DsParameter {
        channel: u8,
    },
    Tim(Tim),
    Country(Country),
    BssLoad(BssLoad),
    Rsn(Rsn),
    /// A second RSN element that only newer clients read, so that an access
    /// point can offer WPA3 without confusing older ones.
    RsnOverride(Rsn),
    RsnExtension(RsnExtension),
    RsnExtensionOverride(RsnExtension),
    Wpa(Rsn),
    Wps(Wps),
    OweTransition(OweTransition),
    HtCapabilities(HtCapabilities),
    HtOperation(HtOperation),
    VhtCapabilities(VhtCapabilities),
    VhtOperation(VhtOperation),
    HeCapabilities(HeCapabilities),
    HeOperation(HeOperation),
    He6GhzCapabilities(He6GhzCapabilities),
    EhtCapabilities(EhtCapabilities),
    EhtOperation(EhtOperation),
    MultiLink(MultiLink),
    MobilityDomain(MobilityDomain),
    RmCapabilities(RmCapabilities),
    ExtendedCapabilities(ExtendedCapabilities),
    ReducedNeighborReport(ReducedNeighborReport),
    MultipleBssid(MultipleBssid),
    ApName(ApName),
    /// From a vendor, and not decoded further.
    Vendor {
        oui: [u8; 3],
        kind: Option<u8>,
    },
    /// Valid as far as known, but not decoded.
    Unknown,
    /// Too short, or its content contradicts itself.
    Malformed,
}

/// Decodes all elements in `bytes`. Nothing is dropped: a truncated rest
/// becomes a last, malformed element.
pub fn decode(bytes: &[u8]) -> Vec<Element> {
    let mut elements = Vec::new();
    let mut reader = Reader::new(bytes);
    while !reader.is_empty() {
        let start = reader.rest();
        let Some((id, body)) = next(&mut reader) else {
            elements.push(Element {
                raw: start.to_vec(),
                id: start.first().copied().unwrap_or_default(),
                extension_id: None,
                data: Data::Malformed,
            });
            break;
        };
        let used = start.len() - reader.rest().len();
        let raw = start.get(..used).unwrap_or(start).to_vec();
        let (extension_id, data) = match (id, body.as_slice()) {
            (EXTENSION, [extension, body @ ..]) => {
                (Some(*extension), decode_extension(*extension, body))
            }
            (EXTENSION, []) => (None, Some(Data::Malformed)),
            (_, body) => (None, decode_body(id, body)),
        };
        elements.push(Element {
            raw,
            id,
            extension_id,
            data: data.unwrap_or(Data::Malformed),
        });
    }
    elements
}

/// Reads one element and joins its fragments.
fn next(reader: &mut Reader<'_>) -> Option<(u8, Vec<u8>)> {
    let id = reader.u8()?;
    let mut len = reader.u8()?;
    let mut body = reader.take(len.into())?.to_vec();
    while len == u8::MAX && reader.rest().first() == Some(&FRAGMENT) {
        // A damaged fragment stays in the input and is reported by itself.
        let mut ahead = reader.clone();
        ahead.u8()?;
        let Some(part) = ahead.u8().and_then(|l| Some((l, ahead.take(l.into())?))) else {
            break;
        };
        len = part.0;
        body.extend_from_slice(part.1);
        *reader = ahead;
    }
    Some((id, body))
}

/// `None` means malformed.
fn decode_body(id: u8, body: &[u8]) -> Option<Data> {
    let r = &mut Reader::new(body);
    Some(match id {
        0 => Data::Ssid(Ssid::new(body)?),
        1 => Data::Rates(rates(body)?),
        3 => Data::DsParameter { channel: r.u8()? },
        5 => Data::Tim(Tim::parse(r)?),
        7 => Data::Country(Country::parse(r)?),
        11 => Data::BssLoad(BssLoad::parse(r)?),
        45 => Data::HtCapabilities(HtCapabilities::parse(r)?),
        48 => Data::Rsn(Rsn::parse(r)?),
        50 => Data::ExtendedRates(rates(body)?),
        54 => Data::MobilityDomain(MobilityDomain::parse(r)?),
        61 => Data::HtOperation(HtOperation::parse(r)?),
        70 => Data::RmCapabilities(RmCapabilities(r.array()?)),
        71 => Data::MultipleBssid(MultipleBssid::parse(r)?),
        127 => Data::ExtendedCapabilities(ExtendedCapabilities(body.to_vec())),
        133 => Data::ApName(ApName::parse_cisco(r)?),
        191 => Data::VhtCapabilities(VhtCapabilities::parse(r)?),
        192 => Data::VhtOperation(VhtOperation::parse(r)?),
        201 => Data::ReducedNeighborReport(ReducedNeighborReport::parse(r)?),
        VENDOR => return decode_vendor(r),
        244 => Data::RsnExtension(RsnExtension::parse(body)?),
        _ => Data::Unknown,
    })
}

fn decode_extension(id: u8, body: &[u8]) -> Option<Data> {
    let r = &mut Reader::new(body);
    Some(match id {
        35 => Data::HeCapabilities(HeCapabilities::parse(r)?),
        36 => Data::HeOperation(HeOperation::parse(r)?),
        59 => Data::He6GhzCapabilities(He6GhzCapabilities::parse(r)?),
        106 => Data::EhtOperation(EhtOperation::parse(r)?),
        107 => Data::MultiLink(MultiLink::parse(r)?),
        108 => Data::EhtCapabilities(EhtCapabilities::parse(r)?),
        _ => Data::Unknown,
    })
}

fn decode_vendor(r: &mut Reader<'_>) -> Option<Data> {
    let oui = r.array()?;
    if let Some(name) = ApName::parse_vendor(oui, &mut r.clone())? {
        return Some(Data::ApName(name));
    }
    let kind = r.u8();
    Some(match (oui, kind) {
        (OUI_MICROSOFT, Some(1)) => Data::Wpa(Rsn::parse(r)?),
        (OUI_MICROSOFT, Some(4)) => Data::Wps(Wps::parse(r)?),
        (OUI_WFA, Some(0x1c)) => Data::OweTransition(OweTransition::parse(r)?),
        (OUI_WFA, Some(0x29 | 0x2a)) => Data::RsnOverride(Rsn::parse(r)?),
        (OUI_WFA, Some(0x2b)) => Data::RsnExtensionOverride(RsnExtension::parse(r.rest())?),
        _ => Data::Vendor { oui, kind },
    })
}

impl Element {
    /// The name of the element, for display. `None` if it is not known.
    pub fn name(&self) -> Option<&'static str> {
        let by_data = match &self.data {
            Data::RsnOverride(_) => Some("RSN override"),
            Data::RsnExtensionOverride(_) => Some("RSN extension override"),
            Data::Wpa(_) => Some("WPA"),
            Data::Wps(_) => Some("Wi-Fi Protected Setup"),
            Data::OweTransition(_) => Some("OWE transition mode"),
            Data::ApName(name) => Some(name.vendor.element()),
            Data::Vendor {
                oui: OUI_MICROSOFT,
                kind: Some(2),
            } => Some("Wi-Fi Multimedia (WMM)"),
            _ => None,
        };
        by_data.or(match (self.id, self.extension_id) {
            (EXTENSION, Some(id)) => match id {
                35 => Some("HE capabilities"),
                36 => Some("HE operation"),
                38 => Some("MU EDCA parameters"),
                39 => Some("Spatial reuse"),
                55 => Some("Multiple BSSID configuration"),
                59 => Some("HE 6 GHz band capabilities"),
                106 => Some("EHT operation"),
                107 => Some("Multi-Link"),
                108 => Some("EHT capabilities"),
                109 => Some("TID-to-link mapping"),
                _ => None,
            },
            (EXTENSION, None) => None,
            (id, _) => match id {
                0 => Some("Network name (SSID)"),
                1 => Some("Supported rates"),
                3 => Some("DS parameter"),
                5 => Some("Traffic indication map (TIM)"),
                7 => Some("Country"),
                11 => Some("BSS load"),
                32 => Some("Power constraint"),
                35 => Some("TPC report"),
                37 => Some("Channel switch announcement"),
                42 => Some("ERP information"),
                45 => Some("HT capabilities"),
                48 => Some("RSN"),
                50 => Some("Extended supported rates"),
                54 => Some("Mobility domain"),
                59 => Some("Supported operating classes"),
                61 => Some("HT operation"),
                70 => Some("RM enabled capabilities"),
                71 => Some("Multiple BSSID"),
                74 => Some("Overlapping BSS scan parameters"),
                107 => Some("Interworking"),
                108 => Some("Advertisement protocol"),
                127 => Some("Extended capabilities"),
                191 => Some("VHT capabilities"),
                192 => Some("VHT operation"),
                195 => Some("Transmit power envelope"),
                201 => Some("Reduced neighbor report"),
                VENDOR => Some("Vendor specific"),
                FRAGMENT => Some("Fragment"),
                244 => Some("RSN extension"),
                _ => None,
            },
        })
    }
}

/// One entry of the supported rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// In units of 500 kbit/s. Clients must support basic rates to join.
    Legacy { half_mbps: u8, basic: bool },
    /// Not a rate: only clients that support this feature may join.
    Requires(u8),
}

fn rates(body: &[u8]) -> Option<Vec<Rate>> {
    // An empty list has no meaning. The standard allows 8 entries, but longer
    // lists are common and harmless.
    (!body.is_empty()).then(|| {
        body.iter()
            .map(|&b| match b {
                0xf9..=0xff => Rate::Requires(b & 0x7f),
                _ => Rate::Legacy {
                    half_mbps: b & 0x7f,
                    basic: b & 0x80 != 0,
                },
            })
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tim {
    pub dtim_count: u8,
    pub dtim_period: u8,
    /// Group traffic is waiting.
    pub multicast: bool,
}

impl Tim {
    fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let tim = Self {
            dtim_count: r.u8()?,
            dtim_period: r.u8()?,
            multicast: r.u8()? & 1 != 0,
        };
        // At least one byte of the traffic map must follow.
        r.u8()?;
        Some(tim)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Country {
    /// Two letters if the access point follows the standard.
    pub code: [u8; 2],
    /// ' ' any, 'I' indoor, 'O' outdoor, or a table number.
    pub environment: u8,
    pub bands: Vec<CountryBand>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CountryBand {
    Channels {
        first: u8,
        count: u8,
        max_dbm: i8,
    },
    Operating {
        extension: u8,
        class: u8,
        coverage: u8,
    },
}

impl Country {
    fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let [a, b, environment] = r.array()?;
        let mut bands = Vec::new();
        // One or two bytes of padding may be left over.
        while let Some([first, second, third]) = r.array() {
            bands.push(if first >= 201 {
                CountryBand::Operating {
                    extension: first,
                    class: second,
                    coverage: third,
                }
            } else {
                CountryBand::Channels {
                    first,
                    count: second,
                    max_dbm: i8::from_le_bytes([third]),
                }
            });
        }
        Some(Self {
            code: [a, b],
            environment,
            bands,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BssLoad {
    pub stations: u16,
    /// Share of time the channel is busy, as `value / 255`.
    pub utilization: u8,
    /// In units of 32 µs per second.
    pub admission_capacity: u16,
}

impl BssLoad {
    fn parse(r: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            stations: r.u16()?,
            utilization: r.u8()?,
            admission_capacity: r.u16()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(bytes: &[u8]) -> Data {
        let mut all = decode(bytes);
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0).data
    }

    #[test]
    fn nothing_is_lost() {
        let bytes = b"\x00\x02Hi\xc8\x01\xaa\x01\x09\x82";
        let all = decode(bytes);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].data, Data::Unknown);
        assert_eq!(all[2].data, Data::Malformed);
        assert_eq!(all[2].raw, b"\x01\x09\x82");
        let raw: Vec<u8> = all.into_iter().flat_map(|e| e.raw).collect();
        assert_eq!(raw, bytes);
        assert_eq!(decode(b""), []);
        assert_eq!(one(b"\x00"), Data::Malformed);
        assert_eq!(one(b"\xff\x00"), Data::Malformed);
    }

    #[test]
    fn fragments_are_joined() {
        let mut bytes = vec![200, 255];
        bytes.extend([1; 255]);
        bytes.extend([FRAGMENT, 2, 7, 8, 0, 1, b'x']);
        let all = decode(&bytes);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].raw.len(), 261);
        // A truncated fragment is reported by itself.
        bytes.truncate(258);
        let all = decode(&bytes);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].raw, [FRAGMENT]);
        // Without a full element before it, a fragment is just unknown.
        assert_eq!(one(&[FRAGMENT, 1, 0]), Data::Unknown);
    }

    #[test]
    fn supported_rates() {
        assert_eq!(
            one(&[1, 3, 0x82, 0x6c, 0xff]),
            Data::Rates(vec![
                Rate::Legacy {
                    half_mbps: 2,
                    basic: true
                },
                Rate::Legacy {
                    half_mbps: 108,
                    basic: false
                },
                Rate::Requires(127),
            ])
        );
        assert_eq!(one(&[1, 0]), Data::Malformed);
    }

    #[test]
    fn tim() {
        assert_eq!(
            one(&[5, 4, 1, 3, 1, 0]),
            Data::Tim(Tim {
                dtim_count: 1,
                dtim_period: 3,
                multicast: true
            })
        );
        assert_eq!(one(&[5, 3, 1, 3, 1]), Data::Malformed);
    }

    #[test]
    fn country() {
        assert_eq!(
            one(b"\x07\x0a\x43\x48\x20\x01\x0d\x14\xc9\x83\x00\x00"),
            Data::Country(Country {
                code: *b"CH",
                environment: b' ',
                bands: vec![
                    CountryBand::Channels {
                        first: 1,
                        count: 13,
                        max_dbm: 20
                    },
                    CountryBand::Operating {
                        extension: 201,
                        class: 131,
                        coverage: 0
                    },
                ],
            })
        );
        assert_eq!(one(b"\x07\x02CH"), Data::Malformed);
    }

    #[test]
    fn bss_load() {
        assert_eq!(
            one(&[11, 5, 3, 0, 128, 0, 0]),
            Data::BssLoad(BssLoad {
                stations: 3,
                utilization: 128,
                admission_capacity: 0
            })
        );
        assert_eq!(one(&[11, 4, 3, 0, 128, 0]), Data::Malformed);
    }

    #[test]
    fn ds_parameter() {
        assert_eq!(one(&[3, 1, 6]), Data::DsParameter { channel: 6 });
        assert_eq!(one(&[3, 0]), Data::Malformed);
    }

    #[test]
    fn vendor_elements() {
        assert_eq!(
            one(&[221, 4, 1, 2, 3, 9]),
            Data::Vendor {
                oui: [1, 2, 3],
                kind: Some(9)
            }
        );
        assert_eq!(one(&[221, 2, 1, 2]), Data::Malformed);
        let wmm = decode(&[221, 4, 0x00, 0x50, 0xf2, 2]);
        assert_eq!(wmm[0].name(), Some("Wi-Fi Multimedia (WMM)"));
    }
}
