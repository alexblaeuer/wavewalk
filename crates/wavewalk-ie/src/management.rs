// SPDX-License-Identifier: GPL-3.0-or-later

//! Roaming, neighbors, several networks on one radio, and Multi-Link.

use crate::{reader::Reader, ssid::Ssid};

/// 802.11r.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobilityDomain {
    pub id: u16,
    pub over_ds: bool,
    pub resource_requests: bool,
}

impl MobilityDomain {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let id = r.u16()?;
        let flags = r.u8()?;
        Some(Self {
            id,
            over_ds: flags & 1 != 0,
            resource_requests: flags & 2 != 0,
        })
    }
}

/// 802.11k.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RmCapabilities(pub [u8; 5]);

impl RmCapabilities {
    pub fn bit(&self, bit: usize) -> bool {
        bit_set(&self.0, bit)
    }

    pub fn neighbor_report(&self) -> bool {
        self.bit(1)
    }

    pub fn beacon_passive(&self) -> bool {
        self.bit(4)
    }

    pub fn beacon_active(&self) -> bool {
        self.bit(5)
    }

    pub fn beacon_table(&self) -> bool {
        self.bit(6)
    }
}

/// A list of flags. Bits after the end count as not set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendedCapabilities(pub Vec<u8>);

impl ExtendedCapabilities {
    pub fn bit(&self, bit: usize) -> bool {
        bit_set(&self.0, bit)
    }

    /// 802.11v: the access point can ask clients to move.
    pub fn bss_transition(&self) -> bool {
        self.bit(19)
    }

    pub fn multiple_bssid(&self) -> bool {
        self.bit(22)
    }

    /// The name is meant to be read as UTF-8.
    pub fn utf8_ssid(&self) -> bool {
        self.bit(48)
    }
}

fn bit_set(bytes: &[u8], bit: usize) -> bool {
    bytes
        .get(bit / 8)
        .is_some_and(|b| b & (1 << (bit % 8)) != 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReducedNeighborReport(pub Vec<NeighborChannel>);

/// Neighbors that share a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeighborChannel {
    pub operating_class: u8,
    pub channel: u8,
    pub neighbors: Vec<Neighbor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Neighbor {
    pub bssid: Option<[u8; 6]>,
    pub short_ssid: Option<u32>,
    /// Raw flags. See [`Self::same_ssid`] and [`Self::colocated`].
    pub parameters: Option<u8>,
    /// Link number, if the neighbor belongs to a Wi-Fi 7 device.
    pub link_id: Option<u8>,
    /// 0 if it belongs to the same Wi-Fi 7 device as the sender.
    pub mld_id: Option<u8>,
}

impl Neighbor {
    pub fn same_ssid(&self) -> Option<bool> {
        self.parameters.map(|p| p & 0x02 != 0)
    }

    /// It is in the same device as the sender.
    pub fn colocated(&self) -> Option<bool> {
        self.parameters.map(|p| p & 0x40 != 0)
    }
}

impl ReducedNeighborReport {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let mut channels = Vec::new();
        while !r.is_empty() {
            let header = r.u16()?;
            let count = (header >> 4 & 0x0f) + 1;
            let len = usize::from(header >> 8);
            let operating_class = r.u8()?;
            let channel = r.u8()?;
            let mut neighbors = Vec::new();
            for _ in 0..count {
                let entry = r.take(len)?;
                // Other types than 0 have a different content.
                if header & 3 == 0 {
                    neighbors.push(neighbor(entry)?);
                }
            }
            channels.push(NeighborChannel {
                operating_class,
                channel,
                neighbors,
            });
        }
        Some(Self(channels))
    }
}

/// The length alone tells which fields an entry has.
fn neighbor(entry: &[u8]) -> Option<Neighbor> {
    let len = entry.len();
    let r = &mut Reader::new(entry);
    let mut result = Neighbor::default();
    if !matches!(len, 1 | 2 | 5..=9 | 11..) {
        return Some(result);
    }
    r.u8()?; // time to the next beacon
    if matches!(len, 7..=9 | 11..) {
        result.bssid = Some(r.array()?);
    }
    if matches!(len, 5 | 6 | 11..) {
        result.short_ssid = Some(r.u32()?);
    }
    if matches!(len, 2 | 6 | 8 | 9 | 12..) {
        result.parameters = Some(r.u8()?);
    }
    if len >= 16 {
        r.u8()?; // power limit
        result.mld_id = Some(r.u8()?);
        result.link_id = Some(r.u8()? & 0x0f);
    }
    Some(result)
}

/// Several networks announced in one beacon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipleBssid {
    /// The group has up to 2 to the power of this many networks.
    pub max_indicator: u8,
    pub networks: Vec<NonTransmittedBss>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonTransmittedBss {
    /// Position in the group, needed for [`MultipleBssid::bssid`].
    pub index: Option<u8>,
    pub ssid: Option<Ssid>,
    pub capability: Option<u16>,
    /// The elements in which this network differs from the sender.
    pub elements: Vec<u8>,
}

impl MultipleBssid {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let max_indicator = r.u8()?;
        let mut networks = Vec::new();
        while !r.is_empty() {
            let id = r.u8()?;
            let len = r.u8()?;
            let profile = r.take(len.into())?;
            if id == 0 {
                networks.push(non_transmitted(profile));
            }
        }
        Some(Self {
            max_indicator,
            networks,
        })
    }

    /// Works out the BSSID of a network from the sender's BSSID.
    pub fn bssid(&self, transmitter: [u8; 6], index: u8) -> Option<[u8; 6]> {
        let [head @ .., last] = transmitter;
        if !(1..=8).contains(&self.max_indicator) {
            return None;
        }
        let mask = u8::MAX >> (8 - self.max_indicator);
        let last = (last & !mask) | (last.wrapping_add(index) & mask);
        let [a, b, c, d, e] = head;
        Some([a, b, c, d, e, last])
    }
}

fn non_transmitted(profile: &[u8]) -> NonTransmittedBss {
    let mut result = NonTransmittedBss {
        index: None,
        ssid: None,
        capability: None,
        elements: profile.to_vec(),
    };
    for element in decode_profile(profile) {
        match element {
            ProfilePart::Ssid(ssid) => result.ssid = Some(ssid),
            ProfilePart::Capability(value) => result.capability = Some(value),
            ProfilePart::Index(value) => result.index = Some(value),
        }
    }
    result
}

enum ProfilePart {
    Ssid(Ssid),
    Capability(u16),
    Index(u8),
}

/// Reads only the parts that identify the network. This does not go through
/// [`crate::decode`], so that nested groups cannot cause deep recursion.
fn decode_profile(profile: &[u8]) -> Vec<ProfilePart> {
    let mut r = Reader::new(profile);
    let mut parts = Vec::new();
    while let Some([id, len]) = r.array() {
        let Some(body) = r.take(len.into()) else {
            break;
        };
        let mut body_reader = Reader::new(body);
        parts.extend(match id {
            0 => Ssid::new(body).map(ProfilePart::Ssid),
            83 => body_reader.u16().map(ProfilePart::Capability),
            85 => body_reader.u8().map(ProfilePart::Index),
            _ => None,
        });
    }
    parts
}

/// Wi-Fi 7 Multi-Link: one device that serves the same network on several
/// channels at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiLink {
    pub kind: MultiLinkKind,
    /// The address of the whole device.
    pub mld_address: Option<[u8; 6]>,
    /// The number of the link this was sent on.
    pub link_id: Option<u8>,
    pub max_simultaneous_links: Option<u8>,
    pub emlsr: Option<bool>,
    /// Further links that are described here. Beacons often leave them out;
    /// the reduced neighbor report then lists them.
    pub links: Vec<LinkProfile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiLinkKind {
    Basic,
    /// Not decoded further.
    Other(u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkProfile {
    pub link_id: u8,
    pub complete: bool,
    pub address: Option<[u8; 6]>,
}

impl MultiLink {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let control = r.u16()?;
        let mut result = Self {
            kind: MultiLinkKind::Basic,
            mld_address: None,
            link_id: None,
            max_simultaneous_links: None,
            emlsr: None,
            links: Vec::new(),
        };
        let kind = control & 0x07;
        if kind != 0 {
            result.kind = MultiLinkKind::Other(kind.to_le_bytes()[0]);
            return Some(result);
        }
        // The length counts itself.
        let len = usize::from(r.u8()?).checked_sub(1)?;
        let common = &mut Reader::new(r.take(len)?);
        let has = |bit: u8| control & (1 << bit) != 0;
        result.mld_address = Some(common.array()?);
        if has(4) {
            result.link_id = Some(common.u8()? & 0x0f);
        }
        if has(5) {
            common.u8()?; // change counter
        }
        if has(6) {
            common.u16()?; // medium synchronization delay
        }
        if has(7) {
            result.emlsr = Some(common.u16()? & 1 != 0);
        }
        if has(8) {
            let links = common.u8()? & 0x0f;
            common.u8()?;
            // The field holds the number minus one.
            result.max_simultaneous_links = Some(links + 1);
        }
        while !r.is_empty() {
            let id = r.u8()?;
            let len = r.u8()?;
            let body = r.take(len.into())?;
            if id == 0 {
                result.links.push(link_profile(&mut Reader::new(body))?);
            }
        }
        Some(result)
    }
}

fn link_profile(r: &mut Reader<'_>) -> Option<LinkProfile> {
    let control = r.u16()?;
    r.u8()?; // length of the following fields
    Some(LinkProfile {
        link_id: control.to_le_bytes()[0] & 0x0f,
        complete: control & 0x10 != 0,
        address: if control & 0x20 != 0 {
            Some(r.array()?)
        } else {
            None
        },
    })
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

    #[test]
    fn mobility_domain() {
        assert_eq!(
            one(&[54], &[0x34, 0x12, 1]),
            Data::MobilityDomain(MobilityDomain {
                id: 0x1234,
                over_ds: true,
                resource_requests: false
            })
        );
        assert_eq!(one(&[54], &[0x34, 0x12]), Data::Malformed);
    }

    #[test]
    fn capability_bits() {
        let Data::RmCapabilities(rm) = one(&[70], &[0x72, 0, 0, 0, 0]) else {
            panic!()
        };
        assert!(rm.neighbor_report() && rm.beacon_active() && !rm.bit(0) && !rm.bit(500));
        assert_eq!(one(&[70], &[0x72]), Data::Malformed);

        let Data::ExtendedCapabilities(e) = one(&[127], &[0, 0, 0x08]) else {
            panic!()
        };
        assert!(e.bss_transition() && !e.utf8_ssid());
        // Short lists are allowed.
        assert_eq!(
            one(&[127], &[]),
            Data::ExtendedCapabilities(ExtendedCapabilities(vec![]))
        );
    }

    #[test]
    fn neighbors() {
        let mut body = vec![0x00, 16, 131, 37, 0xff];
        body.extend([2, 0, 0, 0, 0, 7]);
        body.extend([1, 2, 3, 4, 0x42, 20, 0, 0x12, 0]);
        let Data::ReducedNeighborReport(report) = one(&[201], &body) else {
            panic!()
        };
        let channel = &report.0[0];
        assert_eq!((channel.operating_class, channel.channel), (131, 37));
        let n = &channel.neighbors[0];
        assert_eq!(n.bssid, Some([2, 0, 0, 0, 0, 7]));
        assert_eq!(n.short_ssid, Some(0x0403_0201));
        assert_eq!((n.same_ssid(), n.colocated()), (Some(true), Some(true)));
        assert_eq!((n.mld_id, n.link_id), (Some(0), Some(2)));

        // Every known length, and unknown ones, must be readable.
        for len in 0..=30u8 {
            let mut body = vec![0x00, len, 81, 6];
            body.extend(vec![0; len.into()]);
            assert_ne!(one(&[201], &body), Data::Malformed, "{len}");
            if len > 0 {
                body.pop();
                assert_eq!(one(&[201], &body), Data::Malformed, "{len}");
            }
        }
    }

    #[test]
    fn multiple_bssid() {
        let body = [
            3, 0, 13, 83, 2, 0x11, 0x04, 0, 2, b'H', b'i', 85, 3, 2, 1, 0,
        ];
        let Data::MultipleBssid(m) = one(&[71], &body) else {
            panic!()
        };
        let n = &m.networks[0];
        assert_eq!(n.ssid, Ssid::new(b"Hi"));
        assert_eq!((n.capability, n.index), (Some(0x0411), Some(2)));
        assert_eq!(
            m.bssid([2, 0, 0, 0, 0, 0x17], 2),
            Some([2, 0, 0, 0, 0, 0x11]),
            "the last three bits wrap around"
        );
        assert_eq!(one(&[71], &body[..8]), Data::Malformed);
        assert_eq!(one(&[71], &[]), Data::Malformed);
        let bad = MultipleBssid {
            max_indicator: 200,
            networks: vec![],
        };
        assert_eq!(bad.bssid([0; 6], 1), None);
    }

    #[test]
    fn multi_link() {
        // Link ID, change counter and MLD capabilities, then one more link.
        let mut body = vec![0x30, 0x01, 11, 2, 0, 0, 0, 0, 9, 1, 0, 2, 0];
        body.extend([0, 9, 0x22, 0, 7, 2, 0, 0, 0, 0, 8]);
        let Data::MultiLink(m) = one(&[255, 107], &body) else {
            panic!()
        };
        assert_eq!(m.kind, MultiLinkKind::Basic);
        assert_eq!(m.mld_address, Some([2, 0, 0, 0, 0, 9]));
        assert_eq!((m.link_id, m.max_simultaneous_links), (Some(1), Some(3)));
        assert_eq!(m.emlsr, None);
        assert_eq!(
            m.links,
            [LinkProfile {
                link_id: 2,
                complete: false,
                address: Some([2, 0, 0, 0, 0, 8])
            }]
        );
        for len in (0..body.len()).filter(|l| *l != 13) {
            assert_eq!(one(&[255, 107], &body[..len]), Data::Malformed, "{len}");
        }
        // The length of the common part cannot be zero.
        assert_eq!(one(&[255, 107], &[0, 0, 0]), Data::Malformed);
        assert!(matches!(
            one(&[255, 107], &[2, 0]),
            Data::MultiLink(MultiLink {
                kind: MultiLinkKind::Other(2),
                ..
            })
        ));
    }
}
