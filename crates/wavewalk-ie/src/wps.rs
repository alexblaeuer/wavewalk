// SPDX-License-Identifier: GPL-3.0-or-later

use crate::reader::Reader;

/// Wi-Fi Protected Setup. The texts are chosen by strangers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wps {
    /// 1 = not configured, 2 = configured.
    pub state: Option<u8>,
    pub locked: Option<bool>,
    pub config_methods: Option<u16>,
    pub manufacturer: Option<String>,
    pub model_name: Option<String>,
    pub model_number: Option<String>,
    pub device_name: Option<String>,
    /// For example 0x20 for WPS 2.0.
    pub version2: Option<u8>,
}

impl Wps {
    pub(crate) fn parse(r: &mut Reader<'_>) -> Option<Self> {
        let mut wps = Self::default();
        // Unlike the rest of Wi-Fi, WPS is big-endian.
        while !r.is_empty() {
            let kind = u16::from_be_bytes(r.array()?);
            let len = u16::from_be_bytes(r.array()?);
            let value = r.take(len.into())?;
            let text = || Some(String::from_utf8_lossy(value).trim_end_matches('\0').into());
            match kind {
                0x1008 => wps.config_methods = Some(u16::from_be_bytes(value.try_into().ok()?)),
                0x1011 => wps.device_name = text(),
                0x1021 => wps.manufacturer = text(),
                0x1023 => wps.model_name = text(),
                0x1024 => wps.model_number = text(),
                0x1044 => wps.state = Some(*value.first()?),
                0x1049 => wps.version2 = version2(value).or(wps.version2),
                0x1057 => wps.locked = Some(*value.first()? != 0),
                _ => {}
            }
        }
        Some(wps)
    }
}

/// Looks into the vendor extension of the Wi-Fi Alliance.
fn version2(value: &[u8]) -> Option<u8> {
    let mut r = Reader::new(value.strip_prefix(&[0x00, 0x37, 0x2a])?);
    loop {
        let [id, len] = r.array()?;
        let value = r.take(len.into())?;
        if id == 0 {
            return value.first().copied();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Data, decode};

    #[test]
    fn wps() {
        let body = b"\x00\x50\xf2\x04\x10\x4a\x00\x01\x10\x10\x44\x00\x01\x02\x10\x21\x00\x04Acme\x10\x49\x00\x06\x00\x37\x2a\x00\x01\x20";
        let mut bytes = vec![221, body.len() as u8];
        bytes.extend(body);
        let Data::Wps(wps) = decode(&bytes).remove(0).data else {
            panic!()
        };
        assert_eq!(wps.state, Some(2));
        assert_eq!(wps.manufacturer.as_deref(), Some("Acme"));
        assert_eq!(wps.version2, Some(0x20));
        assert_eq!(wps.locked, None);

        bytes.pop();
        bytes[1] -= 1;
        assert_eq!(decode(&bytes)[0].data, Data::Malformed);
    }
}
