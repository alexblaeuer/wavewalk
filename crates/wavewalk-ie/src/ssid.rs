// SPDX-License-Identifier: GPL-3.0-or-later

//! The network name.

use std::fmt::{self, Write};

const SSID_MAX_LEN: usize = 32;

/// A network name. It is any 0 to 32 bytes, chosen by a stranger.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ssid {
    /// The access point hides its name: it sends an empty one, or only zeros.
    Hidden,
    Name(Vec<u8>),
}

impl Ssid {
    /// `None` if the name is longer than the standard allows.
    pub fn new(bytes: &[u8]) -> Option<Self> {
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
        write_printable(f, bytes)
    }
}

/// Other texts from the air need the same care as names.
pub fn printable(bytes: &[u8]) -> String {
    let mut text = String::new();
    // Writing to a string cannot fail.
    let _ = write_printable(&mut text, bytes);
    text
}

fn write_printable(f: &mut impl Write, bytes: &[u8]) -> fmt::Result {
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

/// Characters that could send terminal commands, or reorder or hide text.
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn write_hex(f: &mut impl Write, bytes: &[u8]) -> fmt::Result {
    bytes.iter().try_for_each(|b| write!(f, "\\x{b:02x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(Ssid::new(b"Home"), Some(Ssid::Name(b"Home".to_vec())));
        assert_eq!(Ssid::new(b""), Some(Ssid::Hidden));
        assert_eq!(Ssid::new(&[0; 8]), Some(Ssid::Hidden));
        assert!(Ssid::new(&[b'a'; 32]).is_some());
        assert_eq!(Ssid::new(&[b'a'; 33]), None);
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
