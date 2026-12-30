// SPDX-License-Identifier: GPL-3.0-or-later

//! The name that some business access points give themselves. There is no
//! standard element for it, so each vendor has an own form.

use crate::{reader::Reader, ssid::printable};

/// Set by whoever runs the access point, so not safe as markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApName {
    /// Whose form of the element this is.
    pub vendor: ApVendor,
    /// Without padding. Empty if the access point has no name.
    pub name: Vec<u8>,
    /// Only Cisco tells this here.
    pub clients: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApVendor {
    Aerohive,
    Alcatel,
    Arista,
    Aruba,
    Cisco,
    Extreme,
    Fortinet,
    Mist,
    Ruckus,
}

impl ApVendor {
    pub fn name(self) -> &'static str {
        match self {
            Self::Aerohive => "Aerohive",
            Self::Alcatel => "Alcatel-Lucent",
            Self::Arista => "Arista",
            Self::Aruba => "Aruba",
            Self::Cisco => "Cisco",
            Self::Extreme => "Extreme",
            Self::Fortinet => "Fortinet",
            Self::Mist => "Mist",
            Self::Ruckus => "Ruckus",
        }
    }

    /// The name of the element in the details.
    pub(crate) fn element(self) -> &'static str {
        match self {
            Self::Aerohive => "AP name (Aerohive)",
            Self::Alcatel => "AP name (Alcatel-Lucent)",
            Self::Arista => "AP name (Arista)",
            Self::Aruba => "AP name (Aruba)",
            Self::Cisco => "AP name and clients (Cisco)",
            Self::Extreme => "AP name (Extreme)",
            Self::Fortinet => "AP name (Fortinet)",
            Self::Mist => "AP name (Mist)",
            Self::Ruckus => "AP name (Ruckus)",
        }
    }
}

impl ApName {
    /// The name as text that is safe to print. `None` if it is empty.
    pub fn text(&self) -> Option<String> {
        let text = printable(&self.name);
        (!text.trim().is_empty()).then_some(text)
    }

    fn new(vendor: ApVendor, name: &[u8]) -> Self {
        let end = name
            .iter()
            .rposition(|b| *b != 0)
            .map_or(0, |last| last + 1);
        Self {
            vendor,
            name: name.get(..end).unwrap_or(name).to_vec(),
            clients: None,
        }
    }

    /// Reads what follows the vendor's number. The inner value is `None` if
    /// it is about something else, the outer one if it is malformed.
    pub(crate) fn parse_vendor(oui: [u8; 3], r: &mut Reader<'_>) -> Option<Option<Self>> {
        let found = |vendor, name| Some(Some(Self::new(vendor, name)));
        match (oui, r.rest()) {
            ([0x00, 0x0b, 0x86], [_, 3, rest @ ..]) => {
                found(ApVendor::Aruba, rest.split_first()?.1)
            }
            ([0x00, 0x11, 0x74], [_, 6, rest @ ..]) => {
                found(ApVendor::Arista, rest.split_first()?.1)
            }
            ([0x5c, 0x5b, 0x35], [1, name @ ..]) => found(ApVendor::Mist, name),
            ([0x00, 0x13, 0x92], [3, name @ ..]) => found(ApVendor::Ruckus, name),
            ([0xdc, 0x08, 0x56], [1, name @ ..]) => found(ApVendor::Alcatel, name),
            // Version and subtype, then length and name.
            ([0x00, 0x19, 0x77], [33, rest @ ..]) => {
                let r = &mut Reader::new(rest);
                r.take(2)?;
                found(ApVendor::Aerohive, with_length(r)?)
            }
            // Seven bytes of unknown meaning come first.
            ([0x00, 0xa0, 0xf8], [1, rest @ ..]) => {
                let r = &mut Reader::new(rest);
                r.take(7)?;
                found(ApVendor::Extreme, with_length(r)?)
            }
            ([0x00, 0x09, 0x0f], [10, 0, rest @ ..]) => {
                let r = &mut Reader::new(rest);
                // A list of name, model and serial number.
                while !r.is_empty() {
                    let kind = r.u8()?;
                    let value = with_length(r)?;
                    if kind == 1 {
                        return found(ApVendor::Fortinet, value);
                    }
                }
                Some(None)
            }
            _ => Some(None),
        }
    }

    /// Cisco uses an element of its own, number 133.
    pub(crate) fn parse_cisco(r: &mut Reader<'_>) -> Option<Self> {
        r.take(10)?;
        let name: [u8; 16] = r.array()?;
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        Some(Self {
            clients: r.u8(),
            ..Self::new(ApVendor::Cisco, name.get(..end)?)
        })
    }
}

fn with_length<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    let length = r.u8()?;
    r.take(length.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Data, decode};

    fn element(id: u8, parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        [&[id, body.len() as u8], &body[..]].concat()
    }

    fn one(bytes: &[u8]) -> Data {
        let mut all = decode(bytes);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].raw, bytes, "nothing may be lost");
        all.remove(0).data
    }

    /// Everything in front of the name, and whether a length is part of it.
    const FORMS: [(ApVendor, &[u8], bool); 8] = [
        (ApVendor::Aruba, &[0x00, 0x0b, 0x86, 1, 3, 0], false),
        (ApVendor::Arista, &[0x00, 0x11, 0x74, 0, 6, 0], false),
        (ApVendor::Mist, &[0x5c, 0x5b, 0x35, 1], false),
        (ApVendor::Ruckus, &[0x00, 0x13, 0x92, 3], false),
        (ApVendor::Alcatel, &[0xdc, 0x08, 0x56, 1], false),
        (ApVendor::Aerohive, &[0x00, 0x19, 0x77, 33, 0, 0], true),
        (
            ApVendor::Extreme,
            &[0x00, 0xa0, 0xf8, 1, 0, 0, 0, 0, 0, 0, 0],
            true,
        ),
        (ApVendor::Fortinet, &[0x00, 0x09, 0x0f, 10, 0, 1], true),
    ];

    fn build(front: &[u8], has_length: bool, name: &[u8]) -> Vec<u8> {
        let length = [name.len() as u8];
        let length = if has_length { &length[..] } else { &[] };
        element(221, &[front, length, name])
    }

    fn name_of(data: Data) -> (ApVendor, Option<String>) {
        match data {
            Data::ApName(name) => (name.vendor, name.text()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn valid_names() {
        for (vendor, front, has_length) in FORMS {
            let bytes = build(front, has_length, b"Hall 2");
            assert_eq!(name_of(one(&bytes)), (vendor, Some("Hall 2".into())));
            // Padding does not belong to the name.
            let bytes = build(front, has_length, b"Hall 2\0\0");
            assert_eq!(name_of(one(&bytes)), (vendor, Some("Hall 2".into())));
        }
        let head = [0; 10];
        let bytes = element(133, &[&head, b"Hall 2\0\0\0\0\0\0\0\0\0\0", &[7, 0, 0, 0]]);
        let Data::ApName(cisco) = one(&bytes) else {
            panic!()
        };
        assert_eq!(cisco.text().as_deref(), Some("Hall 2"));
        assert_eq!((cisco.vendor, cisco.clients), (ApVendor::Cisco, Some(7)));
        let bytes = element(133, &[&head, &[b'x'; 16]]);
        assert_eq!(name_of(one(&bytes)).1, Some("x".repeat(16)));
    }

    #[test]
    fn empty_names_are_not_names() {
        for (vendor, front, has_length) in FORMS {
            for name in [&b""[..], b"\0\0", b"  "] {
                let bytes = build(front, has_length, name);
                assert_eq!(name_of(one(&bytes)), (vendor, None));
            }
        }
        assert_eq!(name_of(one(&element(133, &[&[0; 30]]))).1, None);
    }

    #[test]
    fn hostile_names_are_made_printable() {
        let bytes = build(FORMS[2].1, false, b"\x1b[2J\xff<b>");
        assert_eq!(name_of(one(&bytes)).1.as_deref(), Some("\\x1b[2J\\xff<b>"));
    }

    #[test]
    fn truncated_elements_are_malformed() {
        for (vendor, front, has_length) in FORMS {
            if has_length {
                // The length goes beyond the end.
                let bytes = element(221, &[front, &[7], b"Hall 2"]);
                assert_eq!(one(&bytes), Data::Malformed, "{vendor:?}");
                let bytes = element(221, &[front]);
                assert_eq!(one(&bytes), Data::Malformed, "{vendor:?}");
            }
        }
        // The byte before the name is missing.
        for (_, front, _) in &FORMS[..2] {
            let bytes = element(221, &[&front[..5]]);
            assert_eq!(one(&bytes), Data::Malformed);
        }
        assert_eq!(one(&element(133, &[&[1; 25]])), Data::Malformed);
        assert_eq!(one(&element(133, &[])), Data::Malformed);
        // A truncated element around it.
        let mut bytes = build(FORMS[0].1, false, b"Hall 2");
        bytes.pop();
        assert_eq!(one(&bytes), Data::Malformed);
    }

    #[test]
    fn other_elements_of_these_vendors_stay_unknown() {
        for (vendor, front, _) in FORMS {
            let mut other = front.to_vec();
            // The byte that tells the kind.
            let kind = match vendor {
                ApVendor::Aruba | ApVendor::Arista => 4,
                _ => 3,
            };
            other[kind] = 99;
            let data = one(&element(221, &[&other, b"Hall 2"]));
            assert!(matches!(data, Data::Vendor { .. }), "{vendor:?} {data:?}");
        }
        // A list without a name.
        let fortinet = element(221, &[&[0x00, 0x09, 0x0f, 10, 0, 2, 2], b"XY"]);
        assert!(matches!(one(&fortinet), Data::Vendor { .. }));
        // The name comes second.
        let fortinet = element(
            221,
            &[&[0x00, 0x09, 0x0f, 10, 0, 2, 2], b"XY", &[1, 1], b"Z"],
        );
        assert_eq!(name_of(one(&fortinet)).1.as_deref(), Some("Z"));
    }
}
