// SPDX-License-Identifier: GPL-3.0-or-later

//! What the elements of one network mean together.

use std::fmt;

use crate::{
    element::{Data, Element, Rate},
    phy::{McsMap, SecondaryChannel, WidthInfo},
    security::Security,
    ssid::Ssid,
};

const PRIVACY: u16 = 1 << 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Band {
    Ghz2,
    Ghz5,
    Ghz6,
}

impl Band {
    pub fn from_frequency(mhz: u32) -> Option<Self> {
        match mhz {
            2401..=2495 => Some(Self::Ghz2),
            5150..=5924 => Some(Self::Ghz5),
            5925..=7125 => Some(Self::Ghz6),
            _ => None,
        }
    }

    /// The frequency of a channel number, which only has a meaning together
    /// with the band. It is not checked whether such a channel exists.
    pub fn frequency(self, channel: u8) -> u32 {
        let channel = u32::from(channel);
        match self {
            Self::Ghz2 if channel == 14 => 2484,
            Self::Ghz2 => 2407 + 5 * channel,
            Self::Ghz5 => 5000 + 5 * channel,
            Self::Ghz6 if channel == 2 => 5935,
            Self::Ghz6 => 5950 + 5 * channel,
        }
    }
}

impl fmt::Display for Band {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Ghz2 => "2.4 GHz",
            Self::Ghz5 => "5 GHz",
            Self::Ghz6 => "6 GHz",
        })
    }
}

/// The number of the channel with this center. `None` outside of the bands.
pub fn channel_number(mhz: u32) -> Option<u32> {
    let base = match (Band::from_frequency(mhz)?, mhz) {
        (Band::Ghz2, 2484) => return Some(14),
        (Band::Ghz6, 5935) => return Some(2),
        (Band::Ghz2, _) => 2407,
        (Band::Ghz5, _) => 5000,
        (Band::Ghz6, _) => 5950,
    };
    let offset = mhz.checked_sub(base)?;
    (offset > 0 && offset % 5 == 0).then_some(offset / 5)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Width {
    Mhz20,
    Mhz40,
    Mhz80,
    Mhz160,
    /// Two separate blocks of 80 MHz.
    Mhz80Plus80,
    Mhz320,
}

impl Width {
    /// The sum of both parts for 80+80.
    pub fn mhz(self) -> u16 {
        match self {
            Self::Mhz20 => 20,
            Self::Mhz40 => 40,
            Self::Mhz80 => 80,
            Self::Mhz160 | Self::Mhz80Plus80 => 160,
            Self::Mhz320 => 320,
        }
    }
}

impl fmt::Display for Width {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mhz80Plus80 => f.pad("80+80 MHz"),
            other => f.pad(&format!("{} MHz", other.mhz())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    pub primary_mhz: u32,
    pub width: Width,
    /// The middle of the used range, for 80+80 of the part with the primary
    /// channel.
    pub center_mhz: u32,
    /// The middle of the other part for 80+80.
    pub second_center_mhz: Option<u32>,
    /// 20 MHz parts that are left out ("puncturing"). Bit 0 is the lowest.
    pub disabled_subchannels: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Generation {
    /// 802.11b
    B,
    /// 802.11a
    A,
    /// 802.11g
    G,
    Wifi4,
    Wifi5,
    Wifi6,
    Wifi6E,
    Wifi7,
}

impl fmt::Display for Generation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::B => "802.11b",
            Self::A => "802.11a",
            Self::G => "802.11g",
            Self::Wifi4 => "Wi-Fi 4",
            Self::Wifi5 => "Wi-Fi 5",
            Self::Wifi6 => "Wi-Fi 6",
            Self::Wifi6E => "Wi-Fi 6E",
            Self::Wifi7 => "Wi-Fi 7",
        })
    }
}

/// Values that take more than one element to work out.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// `None` if no valid name was sent.
    pub ssid: Option<Ssid>,
    pub security: Security,
    /// `None` outside of the known bands, or if the elements do not tell.
    pub channel: Option<Channel>,
    pub generation: Option<Generation>,
    pub streams: Option<u8>,
    /// The highest rate the access point advertises for its current channel
    /// width. Theoretical: real speed is far below. It ignores puncturing.
    pub max_rate_mbps: Option<f64>,
    /// 802.11b rates (1, 2, 5.5 and 11 Mbit/s) are enabled.
    pub has_80211b_rates: bool,
    /// Neighbor reports are offered (802.11k).
    pub roaming_k: bool,
    /// The access point can ask clients to move (802.11v).
    pub roaming_v: bool,
    /// Fast transition is offered (802.11r).
    pub roaming_r: bool,
}

impl Summary {
    /// `primary_mhz` is where the network was heard. `capability` is the
    /// capability field of the beacon, which is not an element.
    pub fn new(elements: &[Element], primary_mhz: Option<u32>, capability: Option<u16>) -> Self {
        let band = primary_mhz.and_then(Band::from_frequency);
        let channel = band
            .zip(primary_mhz)
            .and_then(|(band, mhz)| channel(elements, band, mhz));
        let generation = band.and_then(|band| generation(elements, band));
        let modes = channel.map_or(Vec::new(), |c| modes(elements, c.width.mhz()));
        Self {
            ssid: find(elements, |d| match d {
                Data::Ssid(ssid) => Some(ssid.clone()),
                _ => None,
            }),
            security: Security::new(elements, capability.map(|c| c & PRIVACY != 0)),
            channel,
            generation,
            streams: modes.last().map(|m| m.map.streams()).filter(|s| *s > 0),
            max_rate_mbps: modes
                .iter()
                .filter_map(Mode::max_rate)
                .chain(legacy_rates(elements).map(|r| f64::from(r) / 2.0))
                .max_by(f64::total_cmp),
            has_80211b_rates: legacy_rates(elements).any(is_80211b),
            roaming_k: elements
                .iter()
                .any(|e| matches!(&e.data, Data::RmCapabilities(c) if c.neighbor_report())),
            roaming_v: elements
                .iter()
                .any(|e| matches!(&e.data, Data::ExtendedCapabilities(c) if c.bss_transition())),
            roaming_r: elements
                .iter()
                .any(|e| matches!(e.data, Data::MobilityDomain(_))),
        }
    }
}

/// The frequency of the primary channel. Radios also hear neighboring
/// channels, so what the elements say is better than `heard_mhz`, the one the
/// radio was tuned to. If that is missing, the band is concluded from the
/// channel number.
pub fn primary_frequency(elements: &[Element], heard_mhz: Option<u32>) -> Option<u32> {
    let six_ghz = find(elements, |d| match d {
        Data::HeOperation(op) => op.six_ghz.as_ref().map(|six| six.primary_channel),
        _ => None,
    });
    let older = find(elements, |d| match d {
        Data::DsParameter { channel } => Some(*channel),
        _ => None,
    })
    .or_else(|| {
        find(elements, |d| match d {
            Data::HtOperation(op) => Some(op.primary_channel),
            _ => None,
        })
    });
    let stated = |band| {
        match band {
            Band::Ghz2 => older.filter(|c| (1..=14).contains(c)),
            Band::Ghz5 => older.filter(|c| (36..=177).contains(c)),
            Band::Ghz6 => six_ghz.filter(|c| (1..=233).contains(c)),
        }
        .map(|channel| band.frequency(channel))
    };
    match heard_mhz {
        Some(mhz) => Band::from_frequency(mhz).and_then(stated).or(heard_mhz),
        None => [Band::Ghz6, Band::Ghz2, Band::Ghz5]
            .into_iter()
            .find_map(stated),
    }
}

/// The first match counts, should an element appear twice.
fn find<'a, T>(elements: &'a [Element], pick: impl Fn(&'a Data) -> Option<T>) -> Option<T> {
    elements.iter().find_map(|e| pick(&e.data))
}

/// In units of 500 kbit/s.
fn legacy_rates(elements: &[Element]) -> impl Iterator<Item = u8> {
    elements
        .iter()
        .filter_map(|e| match &e.data {
            Data::Rates(rates) | Data::ExtendedRates(rates) => Some(rates),
            _ => None,
        })
        .flatten()
        .filter_map(|rate| match rate {
            Rate::Legacy { half_mbps, .. } => Some(*half_mbps),
            Rate::Requires(_) => None,
        })
}

fn is_80211b(half_mbps: u8) -> bool {
    matches!(half_mbps, 2 | 4 | 11 | 22)
}

fn generation(elements: &[Element], band: Band) -> Option<Generation> {
    let has = |pick: fn(&Data) -> bool| elements.iter().any(|e| pick(&e.data));
    if has(|d| matches!(d, Data::EhtCapabilities(_))) {
        Some(Generation::Wifi7)
    } else if has(|d| matches!(d, Data::HeCapabilities(_))) {
        Some(match band {
            Band::Ghz6 => Generation::Wifi6E,
            _ => Generation::Wifi6,
        })
    } else if band == Band::Ghz5 && has(|d| matches!(d, Data::VhtCapabilities(_))) {
        // Some send VHT on 2.4 GHz too, but Wi-Fi 5 is defined for 5 GHz.
        Some(Generation::Wifi5)
    } else if has(|d| matches!(d, Data::HtCapabilities(_))) {
        Some(Generation::Wifi4)
    } else {
        let mut rates = legacy_rates(elements).peekable();
        rates.peek()?;
        Some(match band {
            Band::Ghz2 if rates.all(is_80211b) => Generation::B,
            Band::Ghz2 => Generation::G,
            _ => Generation::A,
        })
    }
}

/// Takes the newest element that describes the channel and does not
/// contradict the frequency on which the network was heard.
fn channel(elements: &[Element], band: Band, primary_mhz: u32) -> Option<Channel> {
    let eht = find(elements, |d| match d {
        Data::EhtOperation(op) => Some(op),
        _ => None,
    });
    let he = find(elements, |d| match d {
        Data::HeOperation(op) => Some(op),
        _ => None,
    });
    let ht = find(elements, |d| match d {
        Data::HtOperation(op) => Some(op),
        _ => None,
    });
    let vht = find(elements, |d| match d {
        Data::VhtOperation(op) => Some(op.channel),
        _ => None,
    });
    let at = |width, center, second| {
        let channel = Channel {
            primary_mhz,
            width,
            center_mhz: band.frequency(center),
            second_center_mhz: second,
            disabled_subchannels: 0,
        };
        is_consistent(&channel).then_some(channel)
    };

    let from_eht = || {
        let op = eht?;
        let info = op.channel?;
        let width = match info.width {
            0 => Width::Mhz20,
            1 => Width::Mhz40,
            2 => Width::Mhz80,
            3 => Width::Mhz160,
            4 => Width::Mhz320,
            _ => return None,
        };
        let center = match width {
            Width::Mhz160 | Width::Mhz320 => info.center_segment_1,
            _ => info.center_segment_0,
        };
        let mut channel = at(width, center, None)?;
        channel.disabled_subchannels = op.disabled_subchannels.unwrap_or(0);
        Some(channel)
    };
    let from_he_6ghz = || {
        let info = he?.six_ghz.as_ref()?.channel;
        match info.width {
            0 => at(Width::Mhz20, info.center_segment_0, None),
            1 => at(Width::Mhz40, info.center_segment_0, None),
            2 => at(Width::Mhz80, info.center_segment_0, None),
            _ => wide(info, band, &at),
        }
    };
    let from_vht = || {
        let mut info = vht.or_else(|| he?.vht_channel)?;
        if info.width == 1 && info.center_segment_1 == 0 {
            // Access points with fewer streams at 160 MHz put it here.
            info.center_segment_1 = ht.map_or(0, |ht| ht.center_segment_2);
        }
        match info.width {
            1 if info.center_segment_1 == 0 => at(Width::Mhz80, info.center_segment_0, None),
            1 => wide(info, band, &at).or_else(|| at(Width::Mhz80, info.center_segment_0, None)),
            // Outdated forms.
            2 => at(Width::Mhz160, info.center_segment_0, None),
            3 => at(
                Width::Mhz80Plus80,
                info.center_segment_0,
                Some(band.frequency(info.center_segment_1)),
            ),
            _ => None,
        }
    };
    let narrow = |width, center_mhz| Channel {
        primary_mhz,
        width,
        center_mhz,
        second_center_mhz: None,
        disabled_subchannels: 0,
    };
    let from_ht = || {
        let ht = ht?;
        match ht.secondary {
            SecondaryChannel::Above if ht.any_width => Some(narrow(Width::Mhz40, primary_mhz + 10)),
            SecondaryChannel::Below if ht.any_width => {
                Some(narrow(Width::Mhz40, primary_mhz.checked_sub(10)?))
            }
            _ => None,
        }
    };

    match band {
        // On 6 GHz there is no older element to fall back to.
        Band::Ghz6 => from_eht().or_else(from_he_6ghz),
        _ => from_eht()
            .or_else(from_vht)
            .or_else(from_ht)
            .or(Some(narrow(Width::Mhz20, primary_mhz))),
    }
}

/// 160 or 80+80 MHz, told apart by the distance between both centers.
fn wide(
    info: WidthInfo,
    band: Band,
    at: &impl Fn(Width, u8, Option<u32>) -> Option<Channel>,
) -> Option<Channel> {
    match info.center_segment_0.abs_diff(info.center_segment_1) {
        8 => at(Width::Mhz160, info.center_segment_1, None),
        17.. => at(
            Width::Mhz80Plus80,
            info.center_segment_0,
            Some(band.frequency(info.center_segment_1)),
        ),
        _ => None,
    }
}

/// The primary channel must be one of the 20 MHz parts of the range.
fn is_consistent(channel: &Channel) -> bool {
    let part = match channel.width {
        Width::Mhz80Plus80 => 80,
        other => u32::from(other.mhz()),
    };
    let Some(lowest) = (channel.center_mhz + 10).checked_sub(part / 2) else {
        return false;
    };
    channel
        .primary_mhz
        .checked_sub(lowest)
        .is_some_and(|offset| offset < part && offset % 20 == 0)
}

/// One way to modulate the signal, for the current width.
struct Mode {
    /// Data carriers.
    carriers: f64,
    /// Length of a symbol with the shortest guard interval.
    symbol_us: f64,
    map: McsMap,
    vht_width: Option<u16>,
}

/// From old to new.
fn modes(elements: &[Element], width: u16) -> Vec<Mode> {
    let mut modes = Vec::new();
    let ht = find(elements, |d| match d {
        Data::HtCapabilities(c) => Some(c),
        _ => None,
    });
    if let Some(ht) = ht {
        let (carriers, short) = if width >= 40 {
            (108.0, ht.short_gi_40())
        } else {
            (52.0, ht.short_gi_20())
        };
        modes.push(Mode {
            carriers,
            symbol_us: if short { 3.6 } else { 4.0 },
            map: ht.mcs_map(),
            vht_width: None,
        });
    }
    let vht = find(elements, |d| match d {
        Data::VhtCapabilities(c) => Some(c),
        _ => None,
    });
    if let Some(vht) = vht {
        let (carriers, short) = match width {
            ..=20 => (52.0, ht.is_some_and(|h| h.short_gi_20())),
            40 => (108.0, ht.is_some_and(|h| h.short_gi_40())),
            80 => (234.0, vht.short_gi_80()),
            _ => (468.0, vht.short_gi_160()),
        };
        modes.push(Mode {
            carriers,
            symbol_us: if short { 3.6 } else { 4.0 },
            map: vht.rx.union(vht.tx),
            vht_width: Some(width),
        });
    }
    let he = find(elements, |d| match d {
        Data::HeCapabilities(c) => Some(c),
        _ => None,
    });
    let Some(he) = he else {
        return modes;
    };
    let carriers = |width| match width {
        ..=20 => 234.0,
        40 => 468.0,
        80 => 980.0,
        160 => 1960.0,
        _ => 3920.0,
    };
    let (rx, tx) = if width >= 160 {
        he.mcs_160.or(he.mcs_80_80).unwrap_or((he.rx_80, he.tx_80))
    } else {
        (he.rx_80, he.tx_80)
    };
    let he_width = match (width, he.mcs_160.or(he.mcs_80_80)) {
        (160.., Some(_)) => 160,
        (160.., None) => 80,
        (narrower, _) => narrower,
    };
    modes.push(Mode {
        carriers: carriers(he_width),
        symbol_us: 13.6,
        map: rx.union(tx),
        vht_width: None,
    });
    let eht = find(elements, |d| match d {
        Data::EhtCapabilities(c) => Some(c),
        _ => None,
    });
    if let Some((rx, tx)) = eht.and_then(|eht| eht.mcs(he, width)) {
        modes.push(Mode {
            carriers: carriers(width),
            symbol_us: 13.6,
            map: rx.union(tx),
            vht_width: None,
        });
    }
    modes
}

impl Mode {
    fn max_rate(&self) -> Option<f64> {
        (1..=8u8)
            .zip(self.map.0)
            .filter_map(|(streams, mcs)| {
                let mcs = (0..=mcs?)
                    .rev()
                    .find(|&mcs| !self.is_excluded(mcs, streams))?;
                Some(self.carriers * bits_per_carrier(mcs)? * f64::from(streams) / self.symbol_us)
            })
            .max_by(f64::total_cmp)
    }

    /// A few combinations are not allowed with VHT.
    fn is_excluded(&self, mcs: u8, streams: u8) -> bool {
        matches!(
            (self.vht_width, mcs, streams),
            (Some(20), 9, 1 | 2 | 4 | 5 | 7 | 8)
                | (Some(80), 6, 3 | 7)
                | (Some(80), 9, 6)
                | (Some(160), 9, 3)
        )
    }
}

/// Modulation times coding rate.
fn bits_per_carrier(mcs: u8) -> Option<f64> {
    Some(match mcs {
        0 => 0.5,
        1 => 1.0,
        2 => 1.5,
        3 => 2.0,
        4 => 3.0,
        5 => 4.0,
        6 => 4.5,
        7 => 5.0,
        8 => 6.0,
        9 => 20.0 / 3.0,
        10 => 7.5,
        11 => 25.0 / 3.0,
        12 => 9.0,
        13 => 10.0,
        _ => return None,
    })
}
