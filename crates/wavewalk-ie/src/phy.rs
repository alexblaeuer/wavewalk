// SPDX-License-Identifier: GPL-3.0-or-later

//! Radio capabilities and channel use: HT (Wi-Fi 4), VHT (5), HE (6), EHT (7).

use crate::reader::Reader;

/// Which modulations work with how many streams, in one direction. Entry 0
/// is for one stream. `None` means that number of streams is not supported,
/// otherwise it is the highest MCS index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McsMap(pub [Option<u8>; 8]);

impl McsMap {
    /// Two bits per stream count, as VHT and HE use them.
    fn from_bits(bits: u16, highest: [u8; 3]) -> Self {
        let mut map = Self::default();
        for (streams, entry) in map.0.iter_mut().enumerate() {
            *entry = highest.get(usize::from(bits >> (2 * streams) & 3)).copied();
        }
        map
    }

    fn vht(bits: u16) -> Self {
        Self::from_bits(bits, [7, 8, 9])
    }

    fn he(bits: u16) -> Self {
        Self::from_bits(bits, [7, 9, 11])
    }

    /// EHT states the number of streams per range of MCS instead.
    fn eht(ranges: impl Iterator<Item = (u8, u8)>) -> Self {
        let mut map = Self::default();
        for (streams, highest) in ranges {
            for entry in map.0.iter_mut().take(streams.into()) {
                *entry = Some(highest);
            }
        }
        map
    }

    /// The highest supported number of streams, 0 if there is none.
    pub fn streams(&self) -> u8 {
        (1..=8u8)
            .zip(self.0)
            .filter_map(|(n, mcs)| mcs.map(|_| n))
            .max()
            .unwrap_or(0)
    }

    /// The better of both for each number of streams.
    pub(crate) fn union(self, other: Self) -> Self {
        let mut map = self;
        for (a, b) in map.0.iter_mut().zip(other.0) {
            *a = (*a).max(b);
        }
        map
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtCapabilities {
    pub info: u16,
    /// Bit `n` stands for MCS `n`, for MCS 0 to 31.
    pub rx_mcs: u32,
}

impl HtCapabilities {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let info = r.u16()?;
        r.u8()?; // frame aggregation
        let rx_mcs = r.u32()?;
        r.take(12 + 2 + 4 + 1)?; // other rates, extended, beamforming, antennas
        Some(Self { info, rx_mcs })
    }

    pub fn supports_40mhz(&self) -> bool {
        self.info & 1 << 1 != 0
    }

    pub fn short_gi_20(&self) -> bool {
        self.info & 1 << 5 != 0
    }

    pub fn short_gi_40(&self) -> bool {
        self.info & 1 << 6 != 0
    }

    pub fn streams(&self) -> u8 {
        self.mcs_map().streams()
    }

    /// MCS 0 to 7 per number of streams.
    pub(crate) fn mcs_map(&self) -> McsMap {
        let mut map = McsMap::default();
        for (entry, mask) in map.0.iter_mut().zip(self.rx_mcs.to_le_bytes()) {
            *entry = (0..8).rev().find(|mcs| mask & (1 << mcs) != 0);
        }
        map
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondaryChannel {
    None,
    Above,
    Below,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HtOperation {
    pub primary_channel: u8,
    pub secondary: SecondaryChannel,
    /// Clients may use more than 20 MHz.
    pub any_width: bool,
    /// Second center channel, used by some Wi-Fi 5 and 6 access points.
    pub center_segment_2: u8,
}

impl HtOperation {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let primary_channel = r.u8()?;
        let first = r.u8()?;
        let second = r.u16()?;
        r.take(2 + 16)?;
        Some(Self {
            primary_channel,
            secondary: match first & 3 {
                1 => SecondaryChannel::Above,
                3 => SecondaryChannel::Below,
                _ => SecondaryChannel::None,
            },
            any_width: first & 4 != 0,
            center_segment_2: (second >> 5).to_le_bytes()[0],
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VhtCapabilities {
    pub info: u32,
    pub rx: McsMap,
    pub tx: McsMap,
}

impl VhtCapabilities {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let info = r.u32()?;
        let rx = McsMap::vht(r.u16()?);
        r.u16()?; // highest rate, rarely filled in
        let tx = McsMap::vht(r.u16()?);
        r.u16()?;
        Some(Self { info, rx, tx })
    }

    pub fn short_gi_80(&self) -> bool {
        self.info & 1 << 5 != 0
    }

    pub fn short_gi_160(&self) -> bool {
        self.info & 1 << 6 != 0
    }

    pub fn su_beamformer(&self) -> bool {
        self.info & 1 << 11 != 0
    }

    pub fn mu_beamformer(&self) -> bool {
        self.info & 1 << 19 != 0
    }
}

/// How VHT, and in part HE, tell the width and center of the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidthInfo {
    pub width: u8,
    pub center_segment_0: u8,
    pub center_segment_1: u8,
}

impl WidthInfo {
    fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let [width, center_segment_0, center_segment_1] = r.array()?;
        Some(Self {
            width,
            center_segment_0,
            center_segment_1,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VhtOperation {
    pub channel: WidthInfo,
    pub basic_mcs: McsMap,
}

impl VhtOperation {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            channel: WidthInfo::parse(r)?,
            basic_mcs: McsMap::vht(r.u16()?),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeCapabilities {
    pub mac: [u8; 6],
    pub phy: [u8; 11],
    pub rx_80: McsMap,
    pub tx_80: McsMap,
    /// Receive and transmit. Set if 160 MHz is supported.
    pub mcs_160: Option<(McsMap, McsMap)>,
    /// Set if 80+80 MHz is supported.
    pub mcs_80_80: Option<(McsMap, McsMap)>,
}

impl HeCapabilities {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let mac = r.array()?;
        let phy: [u8; 11] = r.array()?;
        let mut maps = || Some((McsMap::he(r.u16()?), McsMap::he(r.u16()?)));
        let (rx_80, tx_80) = maps()?;
        let has = |bit: u8| phy[0] & (1 << bit) != 0;
        let mcs_160 = if has(3) { Some(maps()?) } else { None };
        let mcs_80_80 = if has(4) { Some(maps()?) } else { None };
        Some(Self {
            mac,
            phy,
            rx_80,
            tx_80,
            mcs_160,
            mcs_80_80,
        })
    }

    pub fn supports_40mhz_in_2ghz(&self) -> bool {
        self.phy[0] & 1 << 1 != 0
    }

    pub fn supports_80mhz(&self) -> bool {
        self.phy[0] & 1 << 2 != 0
    }

    pub fn supports_160mhz(&self) -> bool {
        self.phy[0] & 1 << 3 != 0
    }

    pub fn target_wake_time(&self) -> bool {
        self.mac[0] & 1 << 2 != 0
    }

    pub fn su_beamformer(&self) -> bool {
        self.phy[3] & 1 << 7 != 0
    }

    pub fn mu_beamformer(&self) -> bool {
        self.phy[4] & 1 << 1 != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeOperation {
    pub parameters: u32,
    /// `None` if coloring is switched off.
    pub bss_color: Option<u8>,
    pub vht_channel: Option<WidthInfo>,
    pub six_ghz: Option<He6GhzOperation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct He6GhzOperation {
    pub primary_channel: u8,
    /// Its width is 0 to 3 for 20, 40, 80, and 160 or 80+80 MHz.
    pub channel: WidthInfo,
    pub duplicate_beacon: bool,
    /// 0 indoor, 1 standard power, 2 very low power.
    pub regulatory: u8,
    pub minimum_rate_mbps: u8,
}

impl HeOperation {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let parameters = r.u24()?;
        let color = r.u8()?;
        r.u16()?; // basic MCS set
        let has = |bit: u8| parameters & (1 << bit) != 0;
        let vht_channel = if has(14) {
            Some(WidthInfo::parse(r)?)
        } else {
            None
        };
        if has(15) {
            r.u8()?; // co-hosted networks
        }
        let six_ghz = if has(17) {
            let [
                primary_channel,
                control,
                center_segment_0,
                center_segment_1,
                rate,
            ] = r.array()?;
            Some(He6GhzOperation {
                primary_channel,
                channel: WidthInfo {
                    width: control & 3,
                    center_segment_0,
                    center_segment_1,
                },
                duplicate_beacon: control & 4 != 0,
                regulatory: control >> 3 & 7,
                minimum_rate_mbps: rate,
            })
        } else {
            None
        };
        Some(Self {
            parameters,
            bss_color: (color & 0x80 == 0).then_some(color & 0x3f),
            vht_channel,
            six_ghz,
        })
    }

    pub fn target_wake_time_required(&self) -> bool {
        self.parameters & 1 << 3 != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct He6GhzCapabilities(pub u16);

impl He6GhzCapabilities {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        r.u16().map(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EhtCapabilities {
    pub mac: [u8; 2],
    pub phy: [u8; 9],
    /// How to read this depends on the HE capabilities, see [`Self::mcs`].
    pub mcs_and_later: Vec<u8>,
}

impl EhtCapabilities {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            mac: r.array()?,
            phy: r.array()?,
            // Every access point sends at least one set of three bytes.
            mcs_and_later: r.clone().take(3).map(|_| r.rest().to_vec())?,
        })
    }

    pub fn supports_320mhz(&self) -> bool {
        self.phy[0] & 1 << 1 != 0
    }

    /// Receive and transmit maps for a channel width. `None` if the access
    /// point does not support the width with EHT.
    pub fn mcs(&self, he: &HeCapabilities, width_mhz: u16) -> Option<(McsMap, McsMap)> {
        // On 2.4 GHz only the 40 MHz bit is used, and there is one set.
        let only_2ghz = he.supports_40mhz_in_2ghz();
        let has_160 = he.supports_160mhz() && !only_2ghz;
        let has_320 = self.supports_320mhz() && !only_2ghz;
        let position = match width_mhz {
            ..=80 => 0,
            160 if has_160 => 1,
            320 if has_320 => 1 + usize::from(has_160),
            _ => return None,
        };
        let set = self.mcs_and_later.as_chunks::<3>().0.get(position)?;
        let map = |shift: u8| {
            McsMap::eht(
                set.iter()
                    .map(|b| (b >> shift & 0x0f).min(8))
                    .zip([9, 11, 13]),
            )
        };
        Some((map(0), map(4)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EhtOperation {
    /// Its width is 0 to 4 for 20, 40, 80, 160 and 320 MHz. Left out if HE
    /// and VHT already say all there is to say.
    pub channel: Option<WidthInfo>,
    /// Bit `n` set: the 20 MHz part `n`, from the lowest, is not used.
    pub disabled_subchannels: Option<u16>,
}

impl EhtOperation {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let parameters = r.u8()?;
        r.u32()?; // basic MCS set
        let (mut channel, mut disabled_subchannels) = (None, None);
        if parameters & 1 != 0 {
            let mut info = WidthInfo::parse(r)?;
            info.width &= 7;
            channel = Some(info);
            if parameters & 2 != 0 {
                disabled_subchannels = Some(r.u16()?);
            }
        }
        Some(Self {
            channel,
            disabled_subchannels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Data, decode};

    fn one(id: &[u8], body: &[u8]) -> Data {
        let mut bytes = vec![id[0], (body.len() + id.len() - 1) as u8];
        bytes.extend(&id[1..]);
        bytes.extend(body);
        decode(&bytes).remove(0).data
    }

    /// The body is valid, and malformed when one byte shorter.
    fn exact(id: &[u8], body: &[u8]) -> Data {
        assert_eq!(one(id, &body[..body.len() - 1]), Data::Malformed);
        assert_eq!(one(id, &[]), Data::Malformed);
        one(id, body)
    }

    fn he(phy0: u8) -> HeCapabilities {
        let mut body = vec![0; 17];
        body[6] = phy0;
        body.extend([0xff; 12]);
        HeCapabilities::parse(&mut Reader::new(&body)).unwrap()
    }

    #[test]
    fn ht_capabilities() {
        let mut body = vec![0x62, 0, 0, 0xff, 0xff];
        body.resize(26, 0);
        let Data::HtCapabilities(ht) = exact(&[45], &body) else {
            panic!()
        };
        assert_eq!(ht.streams(), 2);
        assert!(ht.supports_40mhz() && ht.short_gi_20() && ht.short_gi_40());
        assert_eq!(ht.mcs_map().0[..3], [Some(7), Some(7), None]);
    }

    #[test]
    fn ht_operation() {
        let mut body = vec![36, 0x05, 0x40, 0x06];
        body.resize(22, 0);
        assert_eq!(
            exact(&[61], &body),
            Data::HtOperation(HtOperation {
                primary_channel: 36,
                secondary: SecondaryChannel::Above,
                any_width: true,
                center_segment_2: 50,
            })
        );
    }

    #[test]
    fn vht() {
        let body = [0x20, 0x08, 0, 0, 0xfa, 0xff, 0, 0, 0xf6, 0xff, 0, 0];
        let Data::VhtCapabilities(vht) = exact(&[191], &body) else {
            panic!()
        };
        assert_eq!(vht.rx.0[..3], [Some(9), Some(9), None]);
        assert_eq!(vht.tx.0[..3], [Some(9), Some(8), None]);
        assert!(vht.short_gi_80() && vht.su_beamformer() && !vht.short_gi_160());

        let Data::VhtOperation(op) = exact(&[192], &[1, 42, 50, 0xfc, 0xff]) else {
            panic!()
        };
        assert_eq!(op.channel.center_segment_1, 50);
        assert_eq!(op.basic_mcs.streams(), 1);
    }

    #[test]
    fn he_capabilities_grow_with_the_width() {
        for (phy0, len) in [(0x04, 21), (0x0c, 25), (0x1c, 29)] {
            let mut body = vec![0; 17];
            body[6] = phy0;
            body.resize(len, 0xfa);
            let Data::HeCapabilities(he) = exact(&[255, 35], &body) else {
                panic!()
            };
            assert_eq!(he.rx_80.0[..3], [Some(11), Some(11), None]);
            assert_eq!(he.mcs_160.is_some(), len > 21);
            assert_eq!(he.mcs_80_80.is_some(), len > 25);
        }
    }

    #[test]
    fn he_operation() {
        let Data::HeOperation(op) = exact(&[255, 36], &[0, 0, 0, 0x85, 0, 0]) else {
            panic!()
        };
        assert_eq!((op.bss_color, op.six_ghz), (None, None));

        let body = [0, 0xc0, 0x02, 7, 0, 0, 1, 42, 0, 3, 37, 0x0b, 39, 47, 6];
        let Data::HeOperation(op) = exact(&[255, 36], &body) else {
            panic!()
        };
        assert_eq!(op.bss_color, Some(7));
        assert_eq!(op.vht_channel.unwrap().center_segment_0, 42);
        let six = op.six_ghz.unwrap();
        assert_eq!((six.primary_channel, six.channel.width), (37, 3));
        assert_eq!((six.regulatory, six.minimum_rate_mbps), (1, 6));
        assert!(!six.duplicate_beacon);
    }

    #[test]
    fn he_6ghz_capabilities() {
        assert_eq!(
            exact(&[255, 59], &[0x3d, 0x01]),
            Data::He6GhzCapabilities(He6GhzCapabilities(0x013d))
        );
    }

    #[test]
    fn eht_operation() {
        assert_eq!(
            exact(&[255, 106], &[0, 0x44, 0x44, 0x44, 0x44]),
            Data::EhtOperation(EhtOperation {
                channel: None,
                disabled_subchannels: None
            })
        );
        let body = [3, 0x44, 0x44, 0x44, 0x44, 0xfc, 47, 63, 0x0c, 0];
        assert_eq!(
            exact(&[255, 106], &body),
            Data::EhtOperation(EhtOperation {
                channel: Some(WidthInfo {
                    width: 4,
                    center_segment_0: 47,
                    center_segment_1: 63
                }),
                disabled_subchannels: Some(0x000c)
            })
        );
    }

    #[test]
    fn eht_capabilities_depend_on_he() {
        let mut body = vec![0, 0, 0x02, 0, 0, 0, 0, 0, 0, 0, 0];
        body.extend([0x22, 0x22, 0x22, 0x44, 0x44, 0x24, 0x11, 0x11, 0x00]);
        let Data::EhtCapabilities(eht) = one(&[255, 108], &body) else {
            panic!()
        };
        let (rx, tx) = eht.mcs(&he(0x0c), 160).unwrap();
        assert_eq!((rx.streams(), rx.0[3]), (4, Some(13)));
        assert_eq!((tx.0[1], tx.0[3]), (Some(13), Some(11)));
        let (rx, _) = eht.mcs(&he(0x0c), 320).unwrap();
        assert_eq!(rx.0[..2], [Some(11), None]);
        // Without 160 MHz, the set for 320 MHz comes second.
        assert_eq!(eht.mcs(&he(0x04), 160), None);
        assert_eq!(eht.mcs(&he(0x04), 320).unwrap().0.streams(), 4);
        assert_eq!(eht.mcs(&he(0x02), 40).unwrap().0.streams(), 2);

        assert_eq!(one(&[255, 108], &body[..13]), Data::Malformed);
    }
}
