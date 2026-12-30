// SPDX-License-Identifier: GPL-3.0-or-later

//! RSN, WPA and related elements, and the one security label made from them.

use std::fmt;

use crate::{
    element::{Data, Element},
    reader::Reader,
    ssid::Ssid,
};

const OUI_RSN: [u8; 3] = [0x00, 0x0f, 0xac];
const OUI_WPA: [u8; 3] = [0x00, 0x50, 0xf2];
const OUI_WFA: [u8; 3] = [0x50, 0x6f, 0x9a];

/// A cipher or a key management method, as an owner and a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Suite {
    pub oui: [u8; 3],
    pub kind: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CipherSuite(pub Suite);

/// "Authentication and key management".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AkmSuite(pub Suite);

impl CipherSuite {
    pub fn is_tkip(self) -> bool {
        matches!(self.0.oui, OUI_RSN | OUI_WPA) && self.0.kind == 2
    }

    pub fn is_wep(self) -> bool {
        matches!(self.0.oui, OUI_RSN | OUI_WPA) && matches!(self.0.kind, 1 | 5)
    }

    pub fn name(self) -> Option<&'static str> {
        if !matches!(self.0.oui, OUI_RSN | OUI_WPA) {
            return None;
        }
        Some(match self.0.kind {
            0 => "Same as group cipher",
            1 => "WEP-40",
            2 => "TKIP",
            4 => "CCMP-128",
            5 => "WEP-104",
            6 => "BIP-CMAC-128",
            7 => "Group traffic not allowed",
            8 => "GCMP-128",
            9 => "GCMP-256",
            10 => "CCMP-256",
            11 => "BIP-GMAC-128",
            12 => "BIP-GMAC-256",
            13 => "BIP-CMAC-256",
            _ => return None,
        })
    }
}

/// What a key management method means for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AkmClass {
    Psk,
    Sae,
    Enterprise,
    /// Enterprise, and meant for WPA3 if management frames are protected.
    EnterpriseSha256,
    Enterprise192,
    Owe,
    Other,
}

impl AkmSuite {
    pub fn name(self) -> Option<&'static str> {
        Some(match (self.0.oui, self.0.kind) {
            (OUI_RSN | OUI_WPA, 1) => "802.1X",
            (OUI_RSN | OUI_WPA, 2) => "PSK",
            (OUI_RSN, 3) => "FT with 802.1X",
            (OUI_RSN, 4) => "FT with PSK",
            (OUI_RSN, 5) => "802.1X with SHA-256",
            (OUI_RSN, 6) => "PSK with SHA-256",
            (OUI_RSN, 7) => "TDLS",
            (OUI_RSN, 8) => "SAE",
            (OUI_RSN, 9) => "FT with SAE",
            (OUI_RSN, 10) => "AP peer key",
            (OUI_RSN, 11) => "802.1X with Suite B",
            (OUI_RSN, 12) => "802.1X with CNSA (192-bit)",
            (OUI_RSN, 13) => "FT with 802.1X and SHA-384",
            (OUI_RSN, 14) => "FILS with SHA-256",
            (OUI_RSN, 15) => "FILS with SHA-384",
            (OUI_RSN, 16) => "FT with FILS and SHA-256",
            (OUI_RSN, 17) => "FT with FILS and SHA-384",
            (OUI_RSN, 18) => "OWE",
            (OUI_RSN, 19) => "FT with PSK and SHA-384",
            (OUI_RSN, 20) => "PSK with SHA-384",
            (OUI_RSN, 21) => "PASN",
            (OUI_RSN, 22) => "FT with 802.1X and SHA-384 (unrestricted)",
            (OUI_RSN, 23) => "802.1X with SHA-384",
            (OUI_RSN, 24) => "SAE with group-dependent hash",
            (OUI_RSN, 25) => "FT with SAE and group-dependent hash",
            (OUI_WFA, 1) => "OSEN",
            (OUI_WFA, 2) => "DPP (Easy Connect)",
            _ => return None,
        })
    }

    fn class(self) -> AkmClass {
        match (self.0.oui, self.0.kind) {
            (OUI_WPA, 1) | (OUI_RSN, 1 | 3 | 11 | 13..=17 | 22) => AkmClass::Enterprise,
            (OUI_RSN, 5 | 23) => AkmClass::EnterpriseSha256,
            (OUI_RSN, 12) => AkmClass::Enterprise192,
            (OUI_WPA, 2) | (OUI_RSN, 2 | 4 | 6 | 19 | 20) => AkmClass::Psk,
            (OUI_RSN, 8 | 9 | 24 | 25) => AkmClass::Sae,
            (OUI_RSN, 18) => AkmClass::Owe,
            _ => AkmClass::Other,
        }
    }
}

/// The content of an RSN or WPA element. Everything after the version is
/// optional; what was left out is `None` or empty here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rsn {
    pub version: u16,
    pub group_cipher: Option<CipherSuite>,
    pub pairwise_ciphers: Vec<CipherSuite>,
    pub akms: Vec<AkmSuite>,
    pub capabilities: Option<u16>,
    pub pmkid_count: u16,
    pub group_management_cipher: Option<CipherSuite>,
}

impl Rsn {
    /// The body of both elements has the same form.
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let mut rsn = Self {
            version: r.u16()?,
            group_cipher: None,
            pairwise_ciphers: Vec::new(),
            akms: Vec::new(),
            capabilities: None,
            pmkid_count: 0,
            group_management_cipher: None,
        };
        // The element may end after any field, but not within one.
        if !r.is_empty() {
            rsn.group_cipher = Some(CipherSuite(suite(r)?));
        }
        if !r.is_empty() {
            rsn.pairwise_ciphers = suites(r)?.into_iter().map(CipherSuite).collect();
        }
        if !r.is_empty() {
            rsn.akms = suites(r)?.into_iter().map(AkmSuite).collect();
        }
        if !r.is_empty() {
            rsn.capabilities = Some(r.u16()?);
        }
        if !r.is_empty() {
            rsn.pmkid_count = r.u16()?;
            r.take(usize::from(rsn.pmkid_count) * 16)?;
        }
        if !r.is_empty() {
            rsn.group_management_cipher = Some(CipherSuite(suite(r)?));
        }
        Some(rsn)
    }

    /// Protection of management frames (802.11w).
    pub fn pmf(&self) -> Pmf {
        match self.capabilities.unwrap_or_default() {
            c if c & 0x40 != 0 => Pmf::Required,
            c if c & 0x80 != 0 => Pmf::Capable,
            _ => Pmf::No,
        }
    }

    fn has_tkip(&self) -> bool {
        self.pairwise_ciphers.iter().any(|c| c.is_tkip())
            || self.group_cipher.is_some_and(CipherSuite::is_tkip)
    }
}

fn suite(r: &mut Reader<'_>) -> Option<Suite> {
    Some(Suite {
        oui: r.array()?,
        kind: r.u8()?,
    })
}

fn suites(r: &mut Reader<'_>) -> Option<Vec<Suite>> {
    let count = r.u16()?;
    (0..count).map(|_| suite(r)).collect()
}

/// RSN extension element (RSNXE).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RsnExtension(pub Vec<u8>);

impl RsnExtension {
    pub(crate) fn parse(body: &[u8]) -> Option<Self> {
        // The first four bits hold the length minus one.
        let len = usize::from(body.first()? & 0x0f) + 1;
        body.get(..len).map(|b| Self(b.to_vec()))
    }

    fn bit(&self, bit: u8) -> bool {
        self.0.first().is_some_and(|b| b & (1 << bit) != 0)
    }

    pub fn protected_twt(&self) -> bool {
        self.bit(4)
    }

    pub fn sae_hash_to_element(&self) -> bool {
        self.bit(5)
    }

    pub fn sae_pk(&self) -> bool {
        self.bit(6)
    }
}

/// Links an open network and its Enhanced Open twin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OweTransition {
    pub bssid: [u8; 6],
    pub ssid: Ssid,
}

impl OweTransition {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let bssid = r.array()?;
        let len = r.u8()?;
        Some(Self {
            bssid,
            ssid: Ssid::new(r.take(len.into())?)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pmf {
    No,
    Capable,
    Required,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Auth {
    Personal,
    Enterprise,
    /// WPA3-Enterprise in 192-bit mode.
    Enterprise192,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecurityMode {
    /// The elements are damaged or missing, so it cannot be told.
    Unknown,
    Open,
    /// Encrypted without a password (OWE). In transition mode, an open
    /// network with the same purpose exists next to it.
    EnhancedOpen {
        transition: bool,
    },
    Wep,
    /// At least one of the versions is true. More than one is a transition
    /// mode, in which old clients still get the older security.
    Wpa {
        wpa1: bool,
        wpa2: bool,
        wpa3: bool,
        auth: Auth,
    },
    /// Protected by a method that is not known here.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Security {
    pub mode: SecurityMode,
    /// The outdated TKIP cipher is in use for some or all traffic.
    pub tkip: bool,
    pub pmf: Pmf,
    /// An open network that points to an Enhanced Open twin.
    pub has_owe_twin: bool,
}

/// The one label, for example `WPA2/WPA3 Personal`.
impl fmt::Display for Security {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.mode {
            SecurityMode::Unknown => f.pad("Unknown"),
            SecurityMode::Open => f.pad("Open"),
            SecurityMode::EnhancedOpen { transition: false } => f.pad("Enhanced Open"),
            SecurityMode::EnhancedOpen { transition: true } => f.pad("Enhanced Open transition"),
            SecurityMode::Wep => f.pad("WEP"),
            SecurityMode::Other => f.pad("Other"),
            SecurityMode::Wpa {
                wpa1,
                wpa2,
                wpa3,
                auth,
            } => {
                let versions: Vec<_> = [(wpa1, "WPA"), (wpa2, "WPA2"), (wpa3, "WPA3")]
                    .into_iter()
                    .filter_map(|(on, name)| on.then_some(name))
                    .collect();
                let auth = match auth {
                    Auth::Personal => "Personal",
                    Auth::Enterprise => "Enterprise",
                    Auth::Enterprise192 => "Enterprise 192-bit",
                };
                f.pad(&format!("{} {auth}", versions.join("/")))
            }
        }
    }
}

impl Security {
    /// `privacy` is the privacy bit of the capability field, if known. It is
    /// the only sign of WEP.
    pub(crate) fn new(elements: &[Element], privacy: Option<bool>) -> Self {
        let wpa = elements.iter().find_map(|e| match &e.data {
            Data::Wpa(wpa) => Some(wpa),
            _ => None,
        });
        let rsn = elements.iter().find_map(|e| match &e.data {
            Data::Rsn(rsn) => Some(rsn),
            _ => None,
        });
        let overrides = || {
            elements.iter().filter_map(|e| match &e.data {
                Data::RsnOverride(rsn) => Some(rsn),
                _ => None,
            })
        };
        let twin = elements
            .iter()
            .any(|e| matches!(e.data, Data::OweTransition(_)));

        let mode = if wpa.is_some() || rsn.is_some() || overrides().next().is_some() {
            protected_mode(wpa, rsn.into_iter().chain(overrides()), twin)
        } else if has_damaged_security(elements) {
            SecurityMode::Unknown
        } else {
            match privacy {
                Some(true) => SecurityMode::Wep,
                Some(false) => SecurityMode::Open,
                None => SecurityMode::Unknown,
            }
        };
        Self {
            mode,
            tkip: wpa.is_some_and(Rsn::has_tkip) || rsn.is_some_and(Rsn::has_tkip),
            pmf: rsn.or_else(|| overrides().next()).map_or(Pmf::No, Rsn::pmf),
            has_owe_twin: twin && mode == SecurityMode::Open,
        }
    }
}

/// An RSN or WPA element exists but cannot be read.
fn has_damaged_security(elements: &[Element]) -> bool {
    elements.iter().any(|e| {
        e.data == Data::Malformed
            && matches!(
                e.raw.as_slice(),
                [48, ..] | [221, _, 0x00, 0x50, 0xf2, 1, ..]
            )
    })
}

/// If a network offers both personal and enterprise methods, which is very
/// rare, it is labeled personal: that is the weaker one.
fn protected_mode<'a>(
    wpa: Option<&Rsn>,
    rsns: impl Iterator<Item = &'a Rsn>,
    owe_twin: bool,
) -> SecurityMode {
    let (mut psk, mut sae, mut owe) = (false, false, false);
    let (mut enterprise, mut enterprise3, mut enterprise192) = (false, false, false);
    for rsn in rsns {
        // The standard's default when the list is left out.
        let default = [AkmSuite(Suite {
            oui: OUI_RSN,
            kind: 1,
        })];
        let akms = if rsn.akms.is_empty() {
            &default[..]
        } else {
            &rsn.akms
        };
        let classes: Vec<_> = akms.iter().map(|a| a.class()).collect();
        let has = |class| classes.contains(&class);
        psk |= has(AkmClass::Psk);
        sae |= has(AkmClass::Sae);
        owe |= has(AkmClass::Owe);
        enterprise192 |= has(AkmClass::Enterprise192);
        // WPA3-Enterprise has no method of its own. It is the SHA-256 method
        // with protected management frames. Offered next to the older method,
        // it is the transition mode.
        let sha256 = has(AkmClass::EnterpriseSha256);
        enterprise3 |= sha256 && rsn.pmf() != Pmf::No;
        enterprise |= has(AkmClass::Enterprise) && !(sha256 && rsn.pmf() == Pmf::Required)
            || sha256 && rsn.pmf() == Pmf::No;
    }
    let wpa1_class = wpa.map(|w| w.akms.first().map_or(AkmClass::Enterprise, |a| a.class()));
    let wpa1 = wpa.is_some();

    if psk || sae || wpa1_class == Some(AkmClass::Psk) {
        SecurityMode::Wpa {
            wpa1,
            wpa2: psk,
            wpa3: sae,
            auth: Auth::Personal,
        }
    } else if enterprise || enterprise3 || wpa1_class == Some(AkmClass::Enterprise) {
        SecurityMode::Wpa {
            wpa1,
            wpa2: enterprise,
            wpa3: enterprise3 || enterprise192,
            auth: Auth::Enterprise,
        }
    } else if enterprise192 {
        SecurityMode::Wpa {
            wpa1,
            wpa2: false,
            wpa3: true,
            auth: Auth::Enterprise192,
        }
    } else if owe {
        SecurityMode::EnhancedOpen {
            transition: owe_twin,
        }
    } else {
        SecurityMode::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode;

    /// An RSN element with CCMP and the given methods.
    fn rsn(akms: &[u8], capabilities: u16) -> Vec<u8> {
        rsn_with(4, akms, capabilities)
    }

    fn rsn_body(cipher: u8, akms: &[u8], capabilities: u16) -> Vec<u8> {
        let mut body = vec![1, 0, 0, 0x0f, 0xac, cipher, 1, 0, 0, 0x0f, 0xac, 4];
        body.extend([akms.len() as u8, 0]);
        for akm in akms {
            body.extend([0, 0x0f, 0xac, *akm]);
        }
        body.extend(capabilities.to_le_bytes());
        body
    }

    fn rsn_with(cipher: u8, akms: &[u8], capabilities: u16) -> Vec<u8> {
        element(48, &rsn_body(cipher, akms, capabilities))
    }

    fn element(id: u8, body: &[u8]) -> Vec<u8> {
        let mut e = vec![id, body.len() as u8];
        e.extend(body);
        e
    }

    fn wpa(akm: u8) -> Vec<u8> {
        element(
            221,
            &[
                0, 0x50, 0xf2, 1, 1, 0, 0, 0x50, 0xf2, 2, 1, 0, 0, 0x50, 0xf2, 2, 1, 0, 0, 0x50,
                0xf2, akm,
            ],
        )
    }

    fn security(parts: &[Vec<u8>], privacy: bool) -> Security {
        Security::new(&decode(&parts.concat()), Some(privacy))
    }

    fn label(parts: &[Vec<u8>]) -> String {
        security(parts, true).to_string()
    }

    #[test]
    fn labels() {
        const MFPC: u16 = 0x80;
        const MFPR: u16 = 0xc0;
        assert_eq!(security(&[], false).to_string(), "Open");
        assert_eq!(label(&[]), "WEP");
        assert_eq!(label(&[wpa(2)]), "WPA Personal");
        assert_eq!(label(&[wpa(1)]), "WPA Enterprise");
        assert_eq!(label(&[wpa(2), rsn(&[2], 0)]), "WPA/WPA2 Personal");
        assert_eq!(label(&[rsn(&[2], 0)]), "WPA2 Personal");
        assert_eq!(label(&[rsn(&[2, 4, 6], MFPC)]), "WPA2 Personal");
        assert_eq!(label(&[rsn(&[2, 8], MFPC)]), "WPA2/WPA3 Personal");
        assert_eq!(label(&[rsn(&[8, 24], MFPR)]), "WPA3 Personal");
        assert_eq!(label(&[rsn(&[1], MFPC)]), "WPA2 Enterprise");
        assert_eq!(label(&[rsn(&[5], 0)]), "WPA2 Enterprise");
        assert_eq!(label(&[rsn(&[1, 5], MFPC)]), "WPA2/WPA3 Enterprise");
        assert_eq!(label(&[rsn(&[3, 5], MFPR)]), "WPA3 Enterprise");
        assert_eq!(label(&[rsn(&[12], MFPR)]), "WPA3 Enterprise 192-bit");
        assert_eq!(label(&[rsn(&[18], MFPR)]), "Enhanced Open");
        assert_eq!(label(&[rsn(&[99], 0)]), "Other");
    }

    #[test]
    fn missing_list_means_enterprise() {
        assert_eq!(label(&[element(48, &[1, 0])]), "WPA2 Enterprise");
    }

    #[test]
    fn owe_transition() {
        let twin = element(221, b"\x50\x6f\x9a\x1c\x02\x00\x00\x00\x00\x01\x02Hi");
        let open = security(std::slice::from_ref(&twin), false);
        assert_eq!(open.mode, SecurityMode::Open);
        assert!(open.has_owe_twin);
        assert_eq!(label(&[rsn(&[18], 0xc0), twin]), "Enhanced Open transition");
    }

    #[test]
    fn wpa3_in_an_override_element() {
        let mut body = vec![0x50, 0x6f, 0x9a, 0x29];
        body.extend(rsn_body(4, &[8], 0xc0));
        assert_eq!(
            label(&[rsn(&[2], 0), element(221, &body)]),
            "WPA2/WPA3 Personal"
        );
    }

    #[test]
    fn tkip_and_pmf() {
        assert!(security(&[wpa(2)], true).tkip);
        assert!(security(&[rsn_with(2, &[2], 0)], true).tkip);
        assert!(!security(&[rsn(&[2], 0)], true).tkip);
        assert_eq!(security(&[rsn(&[8], 0xc0)], true).pmf, Pmf::Required);
        assert_eq!(security(&[rsn(&[2], 0x80)], true).pmf, Pmf::Capable);
    }

    #[test]
    fn damaged_is_unknown_not_wep() {
        assert_eq!(label(&[element(48, &[1])]), "Unknown");
        assert_eq!(
            Security::new(&[], None).mode,
            SecurityMode::Unknown,
            "without the privacy bit, open and WEP look the same"
        );
    }

    #[test]
    fn truncated_within_a_field_is_malformed() {
        let full = rsn(&[2], 0);
        // Ends after: version, group cipher, pairwise, methods, everything.
        let valid = [2, 6, 12, 18, 20];
        for len in 0..=20 {
            let data = decode(&element(48, &full[2..2 + len])).remove(0).data;
            assert_eq!(matches!(data, Data::Rsn(_)), valid.contains(&len), "{len}");
        }
        // A count far beyond the end.
        let lies = element(48, &[1, 0, 0, 0x0f, 0xac, 4, 0xff, 0xff]);
        assert_eq!(decode(&lies)[0].data, Data::Malformed);
    }

    #[test]
    fn rsn_extension() {
        let Data::RsnExtension(e) = decode(&[244, 1, 0x20]).remove(0).data else {
            panic!()
        };
        assert!(e.sae_hash_to_element() && !e.sae_pk());
        assert_eq!(decode(&[244, 1, 0x21])[0].data, Data::Malformed);
        assert_eq!(decode(&[244, 0])[0].data, Data::Malformed);
    }
}
