// SPDX-License-Identifier: GPL-3.0-or-later

//! What is known about an adapter apart from its scan results.

use std::{fs, path::Path, pin::pin};

use futures::StreamExt;
use wavewalk_core::ChannelRule;
use wavewalk_ie::{Band, Width};
use wl_nl80211::{
    Nl80211Handle,
    packet_core::{
        DecodeError, Emitable, NLM_F_DUMP, NLM_F_REQUEST, NetlinkMessage, NetlinkPayload,
        ParseableParametrized,
    },
    packet_generic::{GenlFamily, GenlHeader, GenlMessage},
};

use crate::{
    Interface, SourceError,
    nl80211::{interfaces, io_error, runtime},
};

// Numbers from the kernel's include/uapi/linux/nl80211.h.
const CMD_GET_WIPHY: u8 = 1;
const ATTR_IFINDEX: u16 = 3;
const ATTR_WIPHY_BANDS: u16 = 22;
const ATTR_SUPPORTED_IFTYPES: u16 = 32;
const ATTR_SPLIT_WIPHY_DUMP: u16 = 174;
const BAND_ATTR_FREQS: u16 = 1;
const BAND_ATTR_HT_CAPA: u16 = 4;
const BAND_ATTR_VHT_CAPA: u16 = 8;
const BAND_ATTR_IFTYPE_DATA: u16 = 9;
const IFTYPE_ATTR_HE_CAP_PHY: u16 = 3;
const IFTYPE_ATTR_EHT_CAP_PHY: u16 = 9;
const FREQUENCY_ATTR_FREQ: u16 = 1;
const FREQUENCY_ATTR_DISABLED: u16 = 2;
const FREQUENCY_ATTR_RADAR: u16 = 5;
const FREQUENCY_ATTR_INDOOR_ONLY: u16 = 14;
const IFTYPE_MONITOR: u16 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    pub interface: Interface,
    pub driver: Option<String>,
    pub bus: Option<Bus>,
    /// Empty if the driver does not tell.
    pub bands: Vec<AdapterBand>,
    /// What local rules say about each channel, as the kernel knows them now.
    /// Empty if the driver does not tell.
    pub channels: Vec<ChannelRule>,
    pub can_monitor: Option<bool>,
}

impl Adapter {
    /// The widest channel on any band that may be used.
    pub fn widest(&self) -> Option<Width> {
        self.bands
            .iter()
            .filter(|b| b.is_allowed)
            .map(|b| b.widest)
            .max_by_key(|w| w.mhz())
    }
}

/// How the adapter is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    /// Soldered or on a card inside of the computer.
    Internal,
    Usb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterBand {
    pub band: Band,
    /// What the hardware can do. Local rules may allow less.
    pub widest: Width,
    /// Local rules allow at least one channel.
    pub is_allowed: bool,
}

/// Lists all adapters with their abilities. Fails with
/// [`SourceError::NoAdapter`] if there are none.
pub fn list_adapters() -> Result<Vec<Adapter>, SourceError> {
    runtime()?.block_on(async {
        let (connection, handle, _) = wl_nl80211::new_connection().map_err(io_error)?;
        tokio::spawn(connection);
        let mut adapters = Vec::new();
        for interface in interfaces(&handle).await? {
            // An adapter without details can still scan.
            let messages = capabilities(&handle, interface.index)
                .await
                .unwrap_or_default();
            adapters.push(adapter(interface, &messages, Path::new("/sys/class/net")));
        }
        Ok(adapters)
    })
}

/// The payload of a message about an adapter. `wl-nl80211` 0.9.0 loses the
/// Wi-Fi 6 and 7 abilities when decoding it, so it is read here instead.
#[derive(Debug, Clone)]
struct Wiphy(Vec<u8>);

impl GenlFamily for Wiphy {
    fn family_name() -> &'static str {
        "nl80211"
    }

    fn command(&self) -> u8 {
        CMD_GET_WIPHY
    }

    fn version(&self) -> u8 {
        1
    }
}

impl Emitable for Wiphy {
    fn buffer_len(&self) -> usize {
        self.0.len()
    }

    fn emit(&self, buffer: &mut [u8]) {
        for (to, from) in buffer.iter_mut().zip(&self.0) {
            *to = *from;
        }
    }
}

impl ParseableParametrized<[u8], GenlHeader> for Wiphy {
    fn parse_with_param(buffer: &[u8], _: GenlHeader) -> Result<Self, DecodeError> {
        Ok(Self(buffer.to_vec()))
    }
}

/// `None` if the kernel gives no complete answer.
async fn capabilities(handle: &Nl80211Handle, index: u32) -> Option<Vec<Wiphy>> {
    let mut request = Vec::new();
    push_attribute(&mut request, ATTR_IFINDEX, &index.to_ne_bytes());
    // Without this, the kernel leaves out newer abilities.
    push_attribute(&mut request, ATTR_SPLIT_WIPHY_DUMP, &[]);
    let mut message = NetlinkMessage::from(GenlMessage::from_payload(Wiphy(request)));
    message.header.flags = NLM_F_REQUEST | NLM_F_DUMP;

    let mut handle = handle.handle.clone();
    let mut reply = pin!(handle.request(message).await.ok()?);
    let mut parts = Vec::new();
    while let Some(message) = reply.next().await {
        match message.ok()?.payload {
            NetlinkPayload::InnerMessage(message) => parts.push(message.payload),
            NetlinkPayload::Error(_) => return None,
            _ => {}
        }
    }
    Some(parts)
}

fn push_attribute(out: &mut Vec<u8>, kind: u16, value: &[u8]) {
    let length = u16::try_from(value.len() + 4).unwrap_or(u16::MAX);
    out.extend(length.to_ne_bytes());
    out.extend(kind.to_ne_bytes());
    out.extend(value);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// Splits netlink attributes into kind and value. Ends at the first one that
/// makes no sense.
fn attributes(mut data: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let (header, _) = data.split_first_chunk::<4>()?;
        let [l0, l1, k0, k1] = *header;
        let length = usize::from(u16::from_ne_bytes([l0, l1]));
        // The two highest bits are flags.
        let kind = u16::from_ne_bytes([k0, k1]) & 0x3fff;
        let value = data.get(4..length)?;
        data = data.get(length.next_multiple_of(4)..).unwrap_or_default();
        Some((kind, value))
    })
}

fn adapter(interface: Interface, parts: &[Wiphy], net: &Path) -> Adapter {
    let device = net.join(&interface.name).join("device");
    let link = |name| {
        let target = fs::read_link(device.join(name)).ok()?;
        Some(target.file_name()?.to_string_lossy().into_owned())
    };
    let bus = match link("subsystem").as_deref() {
        Some("usb") => Some(Bus::Usb),
        Some("pci" | "sdio" | "platform") => Some(Bus::Internal),
        _ => None,
    };
    let find = |wanted| {
        parts
            .iter()
            .flat_map(|part| attributes(&part.0))
            .filter(move |(kind, _)| *kind == wanted)
            .map(|(_, value)| value)
    };
    Adapter {
        driver: link("driver"),
        bus,
        bands: bands(find(ATTR_WIPHY_BANDS).flat_map(attributes)),
        channels: channel_rules(find(ATTR_WIPHY_BANDS).flat_map(attributes)),
        can_monitor: find(ATTR_SUPPORTED_IFTYPES)
            .next()
            .map(|modes| attributes(modes).any(|(mode, _)| mode == IFTYPE_MONITOR)),
        interface,
    }
}

/// The kernel spreads the description of a band over several messages.
fn bands<'a>(parts: impl Iterator<Item = (u16, &'a [u8])>) -> Vec<AdapterBand> {
    let mut found: Vec<AdapterBand> = Vec::new();
    for (number, part) in parts {
        let band = match number {
            0 => Band::Ghz2,
            1 => Band::Ghz5,
            3 => Band::Ghz6,
            _ => continue,
        };
        let widest = attributes(part)
            .map(|(kind, value)| widest(band, kind, value))
            .max_by_key(|w| w.mhz())
            .unwrap_or(Width::Mhz20);
        let is_allowed = attributes(part)
            .filter(|(kind, _)| *kind == BAND_ATTR_FREQS)
            .flat_map(|(_, list)| attributes(list))
            .any(|(_, channel)| {
                !attributes(channel).any(|(kind, _)| kind == FREQUENCY_ATTR_DISABLED)
            });
        match found.iter_mut().find(|b| b.band == band) {
            Some(known) => {
                known.is_allowed |= is_allowed;
                if widest.mhz() > known.widest.mhz() {
                    known.widest = widest;
                }
            }
            None => found.push(AdapterBand {
                band,
                widest,
                is_allowed,
            }),
        }
    }
    found.sort_by_key(|b| b.band);
    found
}

/// From low to high frequencies.
fn channel_rules<'a>(parts: impl Iterator<Item = (u16, &'a [u8])>) -> Vec<ChannelRule> {
    let mut rules: Vec<_> = parts
        .flat_map(|(_, part)| attributes(part))
        .filter(|(kind, _)| *kind == BAND_ATTR_FREQS)
        .flat_map(|(_, list)| attributes(list))
        .filter_map(|(_, channel)| {
            let has = |wanted| attributes(channel).any(|(kind, _)| kind == wanted);
            let (_, mhz) = attributes(channel).find(|(kind, _)| *kind == FREQUENCY_ATTR_FREQ)?;
            Some(ChannelRule {
                frequency_mhz: mhz.first_chunk().map(|b| u32::from_ne_bytes(*b))?,
                is_allowed: !has(FREQUENCY_ATTR_DISABLED),
                has_radar: has(FREQUENCY_ATTR_RADAR),
                is_indoor_only: has(FREQUENCY_ATTR_INDOOR_ONLY),
            })
        })
        .collect();
    rules.sort_by_key(|r| r.frequency_mhz);
    rules
}

/// The width that one ability stands for, 20 MHz if it is about something
/// else.
fn widest(band: Band, kind: u16, value: &[u8]) -> Width {
    match (kind, band) {
        (BAND_ATTR_HT_CAPA, _) if u16_from(value) & 0x0002 != 0 => Width::Mhz40,
        (BAND_ATTR_VHT_CAPA, Band::Ghz5) if u32_from(value) & 0x0c != 0 => Width::Mhz160,
        (BAND_ATTR_VHT_CAPA, Band::Ghz5) => Width::Mhz80,
        (BAND_ATTR_IFTYPE_DATA, _) => attributes(value)
            .flat_map(|(_, abilities)| attributes(abilities))
            .map(|(kind, value)| widest_since_wifi6(band, kind, value))
            .max_by_key(|w| w.mhz())
            .unwrap_or(Width::Mhz20),
        _ => Width::Mhz20,
    }
}

fn widest_since_wifi6(band: Band, kind: u16, value: &[u8]) -> Width {
    let byte = value.first().copied().unwrap_or(0);
    match (kind, band) {
        (IFTYPE_ATTR_HE_CAP_PHY, Band::Ghz2) if byte & 0x02 != 0 => Width::Mhz40,
        (IFTYPE_ATTR_HE_CAP_PHY, Band::Ghz5 | Band::Ghz6) if byte & 0x18 != 0 => Width::Mhz160,
        (IFTYPE_ATTR_HE_CAP_PHY, Band::Ghz5 | Band::Ghz6) if byte & 0x04 != 0 => Width::Mhz80,
        (IFTYPE_ATTR_EHT_CAP_PHY, Band::Ghz6) if byte & 0x02 != 0 => Width::Mhz320,
        _ => Width::Mhz20,
    }
}

/// In the byte order of this computer. 0 if it is too short.
fn u16_from(value: &[u8]) -> u16 {
    value.first_chunk().map_or(0, |b| u16::from_ne_bytes(*b))
}

fn u32_from(value: &[u8]) -> u32 {
    value.first_chunk().map_or(0, |b| u32::from_ne_bytes(*b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InterfaceMode;

    fn nested(parts: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (kind, value) in parts {
            push_attribute(&mut out, *kind, value);
        }
        out
    }

    fn wiphy_band(number: u16, abilities: &[(u16, Vec<u8>)]) -> Wiphy {
        let band = nested(&[(number, nested(abilities))]);
        Wiphy(nested(&[(ATTR_WIPHY_BANDS, band)]))
    }

    fn interface() -> Interface {
        Interface {
            index: 1,
            name: "wlan-test".into(),
            mode: InterfaceMode::Managed,
        }
    }

    fn read(parts: &[Wiphy]) -> Adapter {
        adapter(interface(), parts, Path::new("/nonexistent"))
    }

    #[test]
    fn parts_of_a_band_are_joined() {
        let disabled = nested(&[(1, vec![0; 4]), (FREQUENCY_ATTR_DISABLED, vec![])]);
        let enabled = nested(&[(1, vec![0; 4])]);
        // The first entry of the list has the number 1, like another ability.
        let since_wifi6 = nested(&[
            (
                1,
                nested(&[(1, vec![]), (IFTYPE_ATTR_HE_CAP_PHY, vec![0x0c; 11])]),
            ),
            (2, nested(&[(IFTYPE_ATTR_EHT_CAP_PHY, vec![0x02; 9])])),
        ]);
        let parts = [
            wiphy_band(3, &[(BAND_ATTR_IFTYPE_DATA, since_wifi6)]),
            wiphy_band(0, &[(BAND_ATTR_HT_CAPA, 0x0002u16.to_ne_bytes().into())]),
            wiphy_band(
                0,
                &[(
                    BAND_ATTR_FREQS,
                    nested(&[(0, disabled.clone()), (1, enabled)]),
                )],
            ),
            wiphy_band(3, &[(BAND_ATTR_FREQS, nested(&[(0, disabled)]))]),
            wiphy_band(1, &[(BAND_ATTR_VHT_CAPA, 0u32.to_ne_bytes().into())]),
            wiphy_band(2, &[]),
        ];
        let adapter = read(&parts);
        let found = |band, widest, is_allowed| AdapterBand {
            band,
            widest,
            is_allowed,
        };
        assert_eq!(
            adapter.bands,
            [
                found(Band::Ghz2, Width::Mhz40, true),
                found(Band::Ghz5, Width::Mhz80, false),
                found(Band::Ghz6, Width::Mhz320, false),
            ]
        );
        assert_eq!(adapter.widest(), Some(Width::Mhz40), "only allowed bands");
    }

    #[test]
    fn rules_of_each_channel() {
        let channel = |mhz: u32, flags: &[u16]| {
            let mut parts = vec![(FREQUENCY_ATTR_FREQ, mhz.to_ne_bytes().to_vec())];
            parts.extend(flags.iter().map(|flag| (*flag, vec![])));
            nested(&parts)
        };
        let list = |channels: &[Vec<u8>]| {
            let numbered: Vec<_> = (0..).zip(channels.iter().cloned()).collect();
            [(BAND_ATTR_FREQS, nested(&numbered))]
        };
        let parts = [
            wiphy_band(1, &list(&[channel(5180, &[]), channel(5260, &[3, 5, 14])])),
            // Damaged: no frequency, and one that is too short.
            wiphy_band(1, &list(&[nested(&[(5, vec![])]), nested(&[(1, vec![1])])])),
            wiphy_band(0, &list(&[channel(2484, &[2])])),
        ];
        let found: Vec<_> = read(&parts)
            .channels
            .iter()
            .map(|c| {
                let flags = [c.is_allowed, c.has_radar, c.is_indoor_only];
                (c.frequency_mhz, flags)
            })
            .collect();
        assert_eq!(
            found,
            [
                (2484, [false, false, false]),
                (5180, [true, false, false]),
                (5260, [true, true, true]),
            ]
        );
        assert_eq!(read(&[]).channels, []);
    }

    #[test]
    fn unreported_abilities_stay_unknown() {
        let unknown = read(&[]);
        assert_eq!((unknown.can_monitor, unknown.widest()), (None, None));
        assert_eq!((unknown.driver, unknown.bus), (None, None));
        let modes = |mode| {
            Wiphy(nested(&[(
                ATTR_SUPPORTED_IFTYPES,
                nested(&[(mode, vec![])]),
            )]))
        };
        assert_eq!(read(&[modes(2)]).can_monitor, Some(false));
        assert_eq!(read(&[modes(IFTYPE_MONITOR)]).can_monitor, Some(true));
    }

    #[test]
    fn damaged_attributes_end_the_list() {
        for data in [&[][..], &[8, 0], &[0; 8], &[3, 0, 1, 0], &[200, 0, 1, 0, 9]] {
            assert_eq!(attributes(data).count(), 0, "{data:?}");
        }
        assert_eq!(attributes(&[5, 0, 1, 0, 7]).count(), 1, "no padding");
    }
}
