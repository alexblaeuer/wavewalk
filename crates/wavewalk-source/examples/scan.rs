// SPDX-License-Identifier: GPL-3.0-or-later

//! Scans once and prints a table.
//!
//! `scan [INTERFACE] [--no-refresh]`. Without a name it takes the first
//! managed interface.
//!
//! The output holds real network names. Do not commit it.

use std::{cmp::Reverse, process::ExitCode, time::Duration};

use wavewalk_source::{
    InterfaceMode, Nl80211Source, Refresh, ScanSource, Signal, Snapshot, SourceError,
    list_interfaces,
};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), SourceError> {
    let (mut wanted, mut refresh) = (None, true);
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--no-refresh" => refresh = false,
            _ => wanted = Some(argument),
        }
    }

    let interfaces = list_interfaces()?;
    println!("Wi-Fi interfaces:");
    for interface in &interfaces {
        println!("  {} ({})", interface.name, interface.mode);
    }
    let name = wanted
        .or_else(|| {
            interfaces
                .iter()
                .find(|i| i.mode == InterfaceMode::Managed)
                .map(|i| i.name.clone())
        })
        .ok_or(SourceError::NoAdapter)?;

    let mut source = Nl80211Source::open(&name)?;
    if refresh {
        // A failed refresh is reported, and the known results still follow.
        match source.refresh(Duration::from_secs(20)) {
            Ok(Refresh::Completed { channels: Some(n) }) => {
                println!("Scan finished, {n} channels.");
            }
            Ok(Refresh::Completed { channels: None }) => println!("Scan finished."),
            Ok(Refresh::Aborted) => println!("The scan was cancelled. Showing known results."),
            Ok(Refresh::TimedOut) => println!("No scan finished in time. Showing known results."),
            Err(error) => println!("{error}"),
        }
    }
    print(source.snapshot()?);
    Ok(())
}

fn print(mut snapshot: Snapshot) {
    snapshot.observations.sort_by_key(|o| {
        Reverse(match o.signal {
            Some(Signal::Mbm(mbm)) => Some(mbm),
            _ => None,
        })
    });
    println!(
        "\n  {:<17}  {:>5}  {:>10}  {:>8}  {:>8}  NAME",
        "BSSID", "MHZ", "SIGNAL", "AGE", "ELEMENTS"
    );
    for o in &snapshot.observations {
        let bssid = o.bssid.map(|b| format!("{b:02x}")).join(":");
        let signal = match o.signal {
            Some(Signal::Mbm(mbm)) => format!("{:.0} dBm", f64::from(mbm) / 100.0),
            Some(Signal::Unitless(value)) => format!("{value}/100"),
            None => "n/a".into(),
        };
        let age = o
            .age
            .map_or("n/a".into(), |a| format!("{:.1} s", a.as_secs_f64()));
        let name = o.ssid().map_or("(no valid name)".into(), |s| s.to_string());
        println!(
            "{} {bssid:<17}  {:>5}  {signal:>10}  {age:>8}  {:>6} B  {name}",
            if o.associated { '*' } else { ' ' },
            o.frequency_mhz,
            o.elements.len(),
        );
    }
    println!(
        "\n{} networks, {} damaged entries skipped. * = connected",
        snapshot.observations.len(),
        snapshot.skipped
    );

    if snapshot.surveys.is_empty() {
        println!("Channel statistics: not reported by this adapter.");
        return;
    }
    println!(
        "\n  {:>5}  {:>12}  {:>12}  {:>12}",
        "MHZ", "NOISE", "ACTIVE", "BUSY"
    );
    let show = |value: Option<String>| value.unwrap_or("not reported".into());
    for s in &snapshot.surveys {
        println!(
            "  {:>5}  {:>12}  {:>12}  {:>12}",
            s.frequency_mhz,
            show(s.noise_dbm.map(|v| format!("{v} dBm"))),
            show(s.active_ms.map(|v| format!("{v} ms"))),
            show(s.busy_ms.map(|v| format!("{v} ms"))),
        );
    }
}
