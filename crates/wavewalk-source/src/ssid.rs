// SPDX-License-Identifier: GPL-3.0-or-later

//! Decodes the network name only. The full decoder follows in `wavewalk-ie`.

use std::fmt::{self, Write};

const SSID_ELEMENT: u8 = 0;
const SSID_MAX_LEN: usize = 32;

/// A network name. It is any 0 to 32 bytes, chosen by a stranger.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ssid {
    /// The access point hides its name: it sends an empty one, or only zeros.
    Hidden,
    Name(Vec<u8>),
}

impl Ssid {
    /// Finds the name in raw information elements. `None` if there is no name
    /// element, or if it is truncated or too long.
    pub fn from_elements(mut elements: &[u8]) -> Option<Self> {
        while let [id, len, rest @ ..] = elements {
            let (body, next) = rest.split_at_checked(usize::from(*len))?;
            if *id == SSID_ELEMENT {
                return Self::from_bytes(body);
            }
            elements = next;
        }
        None
    }

    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > SSID_MAX_LEN {
            None
        } else if bytes.iter().all(|&b| b == 0) {
            Some(Self::Hidden)
        } else {
            Some(Self::Name(bytes.to_vec()))
        }
    }
}

/// Safe to print in a terminal: control and formatting characters, invalid
/// UTF-8 and backslashes are written as `\xNN`.
impl fmt::Display for Ssid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bytes = match self {
            Self::Hidden => return f.write_str("(hidden)"),
            Self::Name(bytes) => bytes,
        };
        for chunk in bytes.utf8_chunks() {
            for c in chunk.valid().chars() {
                if c == '\\' || is_unsafe(c) {
                    let mut buffer = [0; 4];
                    write_hex(f, c.encode_utf8(&mut buffer).as_bytes())?;
                } else {
                    f.write_char(c)?;
                }
            }
            write_hex(f, chunk.invalid())?;
        }
        Ok(())
    }
}

/// Characters that could send terminal commands, or reorder or hide text.
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn write_hex(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    bytes.iter().try_for_each(|b| write!(f, "\\x{b:02x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(bytes: &[u8]) -> Option<Ssid> {
        Some(Ssid::Name(bytes.to_vec()))
    }

    #[test]
    fn finds_name_after_other_elements() {
        assert_eq!(
            Ssid::from_elements(b"\x01\x02\x82\x84\x00\x04Home\x03\x01\x06"),
            name(b"Home")
        );
    }

    #[test]
    fn hidden_names() {
        assert_eq!(Ssid::from_elements(&[0, 0]), Some(Ssid::Hidden));
        assert_eq!(Ssid::from_elements(&[0, 3, 0, 0, 0]), Some(Ssid::Hidden));
    }

    #[test]
    fn malformed_input_gives_no_name() {
        for bad in [
            &b""[..],
            b"\x00",
            b"\x00\x05Home",
            b"\x01\xff\x00",
            b"\x01\x01\x82",
        ] {
            assert_eq!(Ssid::from_elements(bad), None, "{bad:?}");
        }
        let mut long = vec![0, 33];
        long.extend([b'a'; 33]);
        assert_eq!(Ssid::from_elements(&long), None);
    }

    #[test]
    fn every_truncation_is_survived() {
        let elements = b"\x01\x02\x82\x84\x00\x04Home";
        for end in 0..elements.len() {
            assert_eq!(Ssid::from_elements(&elements[..end]), None);
        }
    }

    #[test]
    fn display_is_safe_for_terminals() {
        let show = |b: &[u8]| Ssid::Name(b.to_vec()).to_string();
        assert_eq!(show("Café 📶".as_bytes()), "Café 📶");
        assert_eq!(show(b"a\x1b[31m\n"), "a\\x1b[31m\\x0a");
        assert_eq!(show(b"a\\b"), "a\\x5cb");
        assert_eq!(show(b"\xff\xfeok"), "\\xff\\xfeok");
        assert_eq!(show("\u{202e}x".as_bytes()), "\\xe2\\x80\\xaex");
    }
}
