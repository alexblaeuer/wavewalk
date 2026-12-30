// SPDX-License-Identifier: GPL-3.0-or-later

//! CSV files for spreadsheets.

use std::time::SystemTime;

use crate::{Field, Network, Row, Signal, Value};

/// One line per network. Values that are not reported stay empty.
pub fn table_csv(rows: &[Row], fields: &[Field], offset_db: f64) -> csv::Result<Vec<u8>> {
    let has_signal = fields.contains(&Field::Signal);
    let is_unitless = |row: &Row| matches!(row.signal, Some(Signal::Unitless(_)));
    let has_unitless = has_signal && rows.iter().any(is_unitless);
    let has_offset = has_signal && offset_db != 0.0;

    let mut out = writer();
    let mut header: Vec<_> = fields.iter().map(|f| title(*f, offset_db)).collect();
    if has_unitless {
        header.push("Signal without Unit (0 to 100)".into());
    }
    if has_offset {
        header.push(OFFSET.into());
    }
    out.write_record(&header)?;
    for row in rows {
        let mut line: Vec<_> = fields.iter().map(|f| cell(*f, row, offset_db)).collect();
        if has_unitless {
            line.push(match row.signal {
                Some(Signal::Unitless(value)) => value.to_string(),
                _ => String::new(),
            });
        }
        if has_offset {
            line.push(number(offset_db));
        }
        out.write_record(&line)?;
    }
    finish(out)
}

/// One line per network and moment, oldest first.
pub fn history_csv<'a>(
    networks: impl IntoIterator<Item = &'a Network>,
    offset_db: f64,
) -> csv::Result<Vec<u8>> {
    let mut out = writer();
    let mut header = vec![
        "Time (UTC)".to_owned(),
        "Name".into(),
        "BSSID".into(),
        title(Field::Signal, offset_db),
        "Noise (dBm)".into(),
    ];
    if offset_db != 0.0 {
        header.push(OFFSET.into());
    }
    out.write_record(&header)?;
    for network in networks {
        let name = harmless(&Row::from(network).name());
        let bssid = network.bssid.to_string();
        for sample in &network.history {
            let dbm = sample.signal.and_then(Signal::dbm);
            let mut line = vec![
                time(sample.at),
                name.clone(),
                bssid.clone(),
                dbm.map(|dbm| number(dbm + offset_db)).unwrap_or_default(),
                sample.noise_dbm.map(|n| n.to_string()).unwrap_or_default(),
            ];
            if offset_db != 0.0 {
                line.push(number(offset_db));
            }
            out.write_record(&line)?;
        }
    }
    finish(out)
}

const OFFSET: &str = "Antenna Offset (dB)";

/// Quotes everything but numbers. Otherwise, a name with a semicolon could
/// still be split by a program that expects semicolons.
fn writer() -> csv::Writer<Vec<u8>> {
    csv::WriterBuilder::new()
        .quote_style(csv::QuoteStyle::NonNumeric)
        .terminator(csv::Terminator::CRLF)
        .from_writer(Vec::new())
}

fn finish(out: csv::Writer<Vec<u8>>) -> csv::Result<Vec<u8>> {
    out.into_inner().map_err(|e| e.into_error().into())
}

fn title(field: Field, offset_db: f64) -> String {
    let title = field.title();
    match field {
        Field::LastSeen | Field::FirstSeen => format!("{title} (UTC)"),
        Field::Signal if offset_db != 0.0 => {
            format!("{title} (dBm, {offset_db:+} dB offset included)")
        }
        _ => match field.unit() {
            Some(unit) => format!("{title} ({unit})"),
            None => title.to_owned(),
        },
    }
}

fn cell(field: Field, row: &Row, offset_db: f64) -> String {
    if field == Field::Name {
        // With the label for hidden networks, as in the table.
        return harmless(&row.name());
    }
    match field.value(row, offset_db) {
        None => String::new(),
        Some(Value::Text(text)) => harmless(&text),
        Some(Value::Number(value)) => number(value),
        Some(Value::Flag(value)) => if value { "Yes" } else { "No" }.to_owned(),
        Some(Value::Time(at)) => time(at),
    }
}

/// With up to two decimals.
fn number(value: f64) -> String {
    // Avoids "-0".
    ((value * 100.0).round() / 100.0 + 0.0).to_string()
}

/// Spreadsheets run texts that begin like a formula. An apostrophe makes them
/// plain text.
fn harmless(text: &str) -> String {
    let is_formula = text.trim_start().starts_with([
        '=', '+', '-', '@', // and their wide forms in East Asian versions
        '＝', '＋', '－', '＠',
    ]);
    if is_formula || text.starts_with(['\t', '\r', '\n']) {
        format!("'{text}")
    } else {
        text.to_owned()
    }
}

/// Such as `2026-12-30 09:05:07.250`, which spreadsheets understand.
fn time(at: SystemTime) -> String {
    let Ok(since) = at.duration_since(SystemTime::UNIX_EPOCH) else {
        return String::new();
    };
    let seconds = since.as_secs();
    let (year, month, day) = date(seconds / 86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
        since.subsec_millis()
    )
}

/// Year, month and day of a day counted from 1970-01-01.
fn date(day: u64) -> (u64, u64, u64) {
    // Counted from 0000-03-01, leap days come last in a year. The calendar
    // repeats every 400 years, which are 146,097 days.
    let day = day + 719_468;
    let era = day / 146_097;
    let day = day % 146_097;
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    (era * 400 + year + next, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bssid, ElementsFrom, Limits, NetworkList, Observation, Snapshot, row::tests::row};
    use std::time::Duration;

    fn text(result: csv::Result<Vec<u8>>) -> String {
        String::from_utf8(result.unwrap()).unwrap()
    }

    /// Reads it back like a spreadsheet.
    fn read(csv: &str) -> Vec<Vec<String>> {
        csv::ReaderBuilder::new()
            .has_headers(false)
            .from_reader(csv.as_bytes())
            .records()
            .map(|line| line.unwrap().iter().map(str::to_owned).collect())
            .collect()
    }

    #[test]
    fn names_survive_and_do_no_harm() {
        let names = [
            ("a,b", "a,b"),
            ("say \"hi\"", "say \"hi\""),
            ("📡 Café; x", "📡 Café; x"),
            ("=1+1", "'=1+1"),
            ("+41", "'+41"),
            ("-1", "'-1"),
            ("@SUM(A1)", "'@SUM(A1)"),
            ("  =1+1", "'  =1+1"),
            ("＝1", "'＝1"),
            ("a=1", "a=1"),
            ("", "Hidden network"),
            // Already made visible by the name itself.
            ("\t=1", "\\x09=1"),
            ("a\nb", "a\\x0ab"),
        ];
        let rows: Vec<_> = names.iter().map(|(name, _)| row(1, name, -50)).collect();
        let csv = text(table_csv(&rows, &[Field::Name], 0.0));
        let lines = read(&csv);
        assert_eq!(lines[0], ["Name"]);
        for (line, (_, expected)) in lines[1..].iter().zip(names) {
            assert_eq!(line, &[expected]);
        }
        assert_eq!(lines.len(), names.len() + 1);
        assert!(
            csv.contains("\"📡 Café; x\""),
            "quoted for other separators"
        );
    }

    #[test]
    fn ap_names_are_exported() {
        let mut named = row(1, "x", -50);
        named.ap_name = Some("=Hall".into());
        let rows = [named, row(2, "x", -50)];
        let lines = read(&text(table_csv(&rows, &[Field::ApName], 0.0)));
        assert_eq!(lines, [["AP Name"], ["'=Hall"], [""]]);
    }

    #[test]
    fn numbers_are_raw_and_missing_values_empty() {
        let mut silent = row(1, "x", -50);
        silent.signal = None;
        silent.vendor = None;
        silent.channel = None;
        let fields = [
            Field::Signal,
            Field::Vendor,
            Field::Width,
            Field::MaxRate,
            Field::ChannelUse,
            Field::LastSeen,
        ];
        let csv = text(table_csv(&[row(1, "x", -48), silent], &fields, 0.0));
        assert_eq!(
            csv,
            "\"Signal (dBm)\",\"Vendor\",\"Width (MHz)\",\"Theoretical Rate (Mbit/s)\",\
             \"Channel Use Reported by AP (%)\",\"Last Seen (UTC)\"\r\n\
             -48,\"Alpnet\",80,866.7,\"\",\"1970-01-01 00:00:00.000\"\r\n\
             \"\",\"\",\"\",866.7,\"\",\"1970-01-01 00:00:00.000\"\r\n"
        );
    }

    #[test]
    fn offset_and_missing_unit_are_visible() {
        let mut unitless = row(2, "y", 0);
        unitless.signal = Some(Signal::Unitless(70));
        let lines = read(&text(table_csv(
            &[row(1, "x", -48), unitless],
            &[Field::Signal],
            2.5,
        )));
        assert_eq!(
            lines,
            [
                [
                    "Signal (dBm, +2.5 dB offset included)",
                    "Signal without Unit (0 to 100)",
                    "Antenna Offset (dB)"
                ],
                ["-45.5", "", "2.5"],
                ["", "70", "2.5"],
            ]
        );
        let without = read(&text(table_csv(&[row(1, "x", -48)], &[Field::Bssid], 2.5)));
        assert_eq!(without[0], ["BSSID"], "no signal, no offset");
    }

    #[test]
    fn all_fields_can_be_exported() {
        let lines = read(&text(table_csv(&[row(1, "x", -48)], &Field::ALL, 0.0)));
        assert!(lines.iter().all(|line| line.len() == Field::ALL.len()));
    }

    #[test]
    fn history() {
        let mut list = NetworkList::new(Limits::file());
        for (second, signal, noise) in [
            (0, Some(Signal::Mbm(-5025)), Some(-90)),
            (1, None, None),
            (2, Some(Signal::Unitless(9)), None),
        ] {
            let at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_798_621_507_250);
            list.update(Snapshot {
                taken_at: at + Duration::from_secs(second),
                observations: vec![Observation {
                    bssid: Bssid([2, 0, 0, 0, 0, 1]),
                    frequency_mhz: Some(2412),
                    signal,
                    noise_dbm: noise,
                    seen_at: None,
                    associated: false,
                    beacon_interval_tu: None,
                    capability: None,
                    elements: b"\0\x02=x".to_vec(),
                    elements_from: ElementsFrom::Beacon,
                    beacon_elements: None,
                }],
                surveys: vec![],
                skipped: 0,
            });
        }
        let lines = read(&text(history_csv(list.iter(), 0.0)));
        assert_eq!(
            lines,
            [
                ["Time (UTC)", "Name", "BSSID", "Signal (dBm)", "Noise (dBm)"],
                [
                    "2026-12-30 09:05:07.250",
                    "'=x",
                    "02:00:00:00:00:01",
                    "-50.25",
                    "-90"
                ],
                [
                    "2026-12-30 09:05:08.250",
                    "'=x",
                    "02:00:00:00:00:01",
                    "",
                    ""
                ],
                [
                    "2026-12-30 09:05:09.250",
                    "'=x",
                    "02:00:00:00:00:01",
                    "",
                    ""
                ],
            ]
        );
        let shifted = read(&text(history_csv(list.iter(), -3.0)));
        assert_eq!(shifted[0][3], "Signal (dBm, -3 dB offset included)");
        assert_eq!(
            (shifted[1][3].as_str(), shifted[1][5].as_str()),
            ("-53.25", "-3")
        );
    }

    #[test]
    fn dates() {
        for (day, expected) in [
            (0, (1970, 1, 1)),
            (59, (1970, 3, 1)),
            (11_016, (2000, 2, 29)),
            (11_017, (2000, 3, 1)),
            (20_817, (2026, 12, 30)),
            (20_819, (2027, 1, 1)),
            (47_540, (2100, 2, 28)),
            (47_541, (2100, 3, 1)),
        ] {
            assert_eq!(date(day), expected);
        }
    }
}
