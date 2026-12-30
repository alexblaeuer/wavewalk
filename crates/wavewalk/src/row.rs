// SPDX-License-Identifier: GPL-3.0-or-later

//! How the values of a network are shown.

use std::time::{Duration, SystemTime};

use wavewalk_core::{Field, Kind, Signal, Totals, Value};
pub use wavewalk_core::{Row, normalize};

pub const NOT_REPORTED: &str = "Not reported";

/// How ages are told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    /// Relative to this moment.
    Live(SystemTime),
    /// Files have no "now".
    File,
}

/// What the display depends on apart from the network itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Context {
    pub clock: Clock,
    /// Added to every signal value in dBm.
    pub offset_db: f64,
}

/// The title of a column.
pub fn header(field: Field, offset_db: f64) -> String {
    match field {
        Field::Signal if offset_db != 0.0 => format!("Signal (dBm, {})", offset(offset_db)),
        // Short, because these columns are narrow.
        Field::MaxRate => "Theoretical Mbit/s".into(),
        Field::ChannelUse => "Use by AP (%)".into(),
        Field::ProtectedFrames => "Protected Frames".into(),
        Field::Rates => "Rates (Mbit/s)".into(),
        _ => match field.unit() {
            Some(unit) => format!("{} ({unit})", field.title()),
            None => field.title().into(),
        },
    }
}

/// Such columns are aligned to the right.
pub fn is_numeric(field: Field) -> bool {
    field.kind() == Kind::Number
}

/// `None` if the value is not reported.
pub fn text(field: Field, row: &Row, context: &Context) -> Option<String> {
    match (field, &row.channel, row.signal) {
        (Field::Name, ..) => return Some(row.name()),
        (Field::Vendor, ..) => return Some(row.vendor.unwrap_or("Unknown").to_owned()),
        // Some drivers give no unit. That must stay visible.
        (Field::Signal, _, Some(Signal::Unitless(value))) => {
            return Some(format!("{value} of 100"));
        }
        // "80+80" is not the same as "160".
        (Field::Width, Some(channel), _) => {
            let text = channel.width.to_string();
            return Some(text.strip_suffix(" MHz").unwrap_or(&text).to_owned());
        }
        _ => {}
    }
    Some(match field.value(row, context.offset_db)? {
        Value::Text(text) => text,
        Value::Number(value) => number(value),
        Value::Flag(value) => if value { "Yes" } else { "No" }.to_owned(),
        Value::Time(at) => match context.clock {
            Clock::Live(now) => age(now.duration_since(at).unwrap_or(Duration::ZERO)),
            Clock::File => clock_time(at),
        },
    })
}

/// The summary of a group in a column. Empty in those that have none.
pub fn group_text(field: Field, title: &str, totals: &Totals, context: &Context) -> String {
    match field {
        Field::Name => format!("{title} ({})", totals.count),
        Field::Signal => totals
            .strongest_dbm
            .map_or(NOT_REPORTED.into(), |dbm| number(dbm + context.offset_db)),
        Field::Channel => totals.channels(),
        Field::Band => totals.bands(),
        _ => String::new(),
    }
}

/// The same in one sentence, for when columns are hidden or cut off.
pub fn group_summary(title: &str, totals: &Totals, context: &Context) -> String {
    let mut parts = vec![match totals.count {
        1 => "1 network".to_owned(),
        n => format!("{n} networks"),
    }];
    if let Some(dbm) = totals.strongest_dbm {
        parts.push(format!("strongest {} dBm", number(dbm + context.offset_db)));
    }
    for (band, channels) in &totals.channels {
        let numbers: Vec<_> = channels.iter().map(ToString::to_string).collect();
        parts.push(format!("{band}: channel {}", numbers.join(", ")));
    }
    format!("{title}\n{}", parts.join("\n"))
}

/// A whole number with a real minus sign.
pub fn number(value: f64) -> String {
    // Avoids "-0".
    format!("{:.0}", value.round() + 0.0).replace('-', "−")
}

/// An antenna offset, always with its sign.
pub fn offset(db: f64) -> String {
    let sign = if db < 0.0 { '−' } else { '+' };
    format!("{sign}{} dB", db.abs())
}

pub fn age(age: Duration) -> String {
    match age.as_secs() {
        // Scans are several seconds apart, so finer steps say nothing.
        0..10 => "Now".into(),
        s @ 10..60 => format!("{} s ago", s / 5 * 5),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

/// Local time of day.
pub fn clock_time(at: SystemTime) -> String {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .and_then(|s| gtk::glib::DateTime::from_unix_local(s).ok())
        .and_then(|t| t.format("%H:%M:%S").ok())
        .map_or("Unknown".into(), Into::into)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use wavewalk_core::{Bssid, SecurityClass, State};
    use wavewalk_ie::{Channel, Generation, Ssid, Width};

    pub fn row(last_byte: u8, name: &str, dbm: i32) -> Row {
        Row {
            bssid: Bssid([0x02, 0, 0x5e, 0, 0xab, last_byte]),
            ssid: Ssid::new(name.as_bytes()),
            is_hidden: name.is_empty(),
            vendor: Some("Alpnet"),
            associated: false,
            signal: Some(Signal::Mbm(dbm * 100)),
            primary_mhz: Some(5180),
            channel: Some(Channel {
                primary_mhz: 5180,
                width: Width::Mhz80,
                center_mhz: 5210,
                second_center_mhz: None,
                disabled_subchannels: 0,
            }),
            security: "WPA2 Personal".into(),
            security_class: SecurityClass::Wpa2Only,
            has_tkip: false,
            generation: Some(Generation::Wifi5),
            max_rate_mbps: Some(866.7),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            state: State::Active,
            noise_dbm: None,
            snr_db: None,
            utilization: None,
            stations: None,
            streams: None,
            beacon_interval_tu: None,
            dtim_period: None,
            country: None,
            rates: None,
            has_80211b_rates: None,
            ciphers: None,
            key_management: None,
            pmf: None,
            wps: None,
            device_name: None,
            ap_name: None,
            roaming_k: None,
            roaming_v: None,
            roaming_r: None,
            mobility_domain: None,
            bss_color: None,
            multi_link_device: None,
            beacon_airtime: None,
            relatives: Vec::new(),
            is_own: false,
        }
    }

    const PLAIN: Context = Context {
        clock: Clock::Live(SystemTime::UNIX_EPOCH),
        offset_db: 0.0,
    };

    fn default_columns() -> Vec<Field> {
        Field::ALL[..Field::DEFAULT_COLUMNS].to_vec()
    }

    #[test]
    fn texts() {
        let mut row = row(1, "Home", -48);
        let texts: Vec<_> = default_columns()
            .into_iter()
            .map(|c| text(c, &row, &PLAIN))
            .collect();
        let expected = [
            "Home",
            "02:00:5e:00:ab:01",
            "Alpnet",
            "−48",
            "36",
            "80",
            "5 GHz",
            "WPA2 Personal",
            "Wi-Fi 5",
            "867",
            "Now",
        ];
        assert_eq!(texts, expected.map(|t| Some(t.to_owned())));

        row.signal = None;
        row.primary_mhz = None;
        row.channel = None;
        row.generation = None;
        row.max_rate_mbps = None;
        let missing: Vec<_> = default_columns()
            .into_iter()
            .filter(|c| text(*c, &row, &PLAIN).is_none())
            .collect();
        use Field::*;
        assert_eq!(missing, [Signal, Channel, Width, Band, Generation, MaxRate]);
    }

    #[test]
    fn decoded_fields() {
        let mut row = row(1, "Home", -48);
        assert_eq!(text(Field::ChannelUse, &row, &PLAIN), None);
        row.utilization = Some(0);
        assert_eq!(text(Field::ChannelUse, &row, &PLAIN).as_deref(), Some("0"));
        row.roaming_k = Some(false);
        assert_eq!(text(Field::RoamingK, &row, &PLAIN).as_deref(), Some("No"));
        if let Some(channel) = &mut row.channel {
            channel.width = Width::Mhz80Plus80;
        }
        assert_eq!(text(Field::Width, &row, &PLAIN).as_deref(), Some("80+80"));
    }

    #[test]
    fn offset_changes_only_dbm() {
        let mut row = row(1, "Home", -48);
        let context = Context {
            offset_db: 2.5,
            ..PLAIN
        };
        let signal = |row: &Row| text(Field::Signal, row, &context).unwrap();
        assert_eq!(signal(&row), "−46");
        row.signal = Some(Signal::Unitless(70));
        assert_eq!(signal(&row), "70 of 100");
        assert_eq!(header(Field::Signal, 2.5), "Signal (dBm, +2.5 dB)");
        assert_eq!(header(Field::Signal, -3.0), "Signal (dBm, −3 dB)");
        assert_eq!(header(Field::Signal, 0.0), "Signal (dBm)");
    }

    #[test]
    fn groups() {
        let totals = Totals::new(&[row(1, "a", -48), row(2, "a", -60)]);
        let context = Context {
            offset_db: 3.0,
            ..PLAIN
        };
        let of = |field| group_text(field, "Home", &totals, &context);
        assert_eq!(of(Field::Name), "Home (2)");
        assert_eq!(of(Field::Signal), "−45");
        assert_eq!(
            (of(Field::Channel), of(Field::Band)),
            ("36".into(), "5 GHz".into())
        );
        assert_eq!(of(Field::Security), "");
        assert_eq!(
            group_summary("Home", &totals, &context),
            "Home\n2 networks\nstrongest −45 dBm\n5 GHz: channel 36"
        );
    }

    #[test]
    fn small_texts() {
        assert_eq!(number(-0.2), "0");
        let seconds = |s| age(Duration::from_secs(s));
        assert_eq!(
            [seconds(3), seconds(47), seconds(125), seconds(7300)],
            ["Now", "45 s ago", "2 min ago", "2 h ago"]
        );
    }
}
