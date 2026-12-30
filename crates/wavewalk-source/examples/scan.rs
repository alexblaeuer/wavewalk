// SPDX-License-Identifier: GPL-3.0-or-later

//! Scans once and prints a table.
//!
//! `scan [INTERFACE] [--no-refresh] [--samples]`. Without a name it takes the
//! first managed interface. `--samples` prints the raw elements instead, in
//! the form that `tools/compare-wireshark.py` reads.
//!
//! The output holds real network names. Do not commit it.

use std::{cmp::Reverse, process::ExitCode, time::Duration};

use wavewalk_ie::{Summary, decode};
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
    let (mut wanted, mut refresh, mut samples) = (None, true, false);
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--no-refresh" => refresh = false,
            "--samples" => samples = true,
            _ => wanted = Some(argument),
        }
    }

    let interfaces = list_interfaces()?;
    eprintln!("Wi-Fi interfaces:");
    for interface in &interfaces {
        eprintln!("  {} ({})", interface.name, interface.mode);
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
                eprintln!("Scan finished, {n} channels.");
            }
            Ok(Refresh::Completed { channels: None }) => eprintln!("Scan finished."),
            Ok(Refresh::Aborted) => eprintln!("The scan was cancelled. Showing known results."),
            Ok(Refresh::TimedOut) => eprintln!("No scan finished in time. Showing known results."),
            Err(error) => eprintln!("{error}"),
        }
    }
    let snapshot = source.snapshot()?;
    if samples {
        print_samples(&snapshot);
    } else {
        print(snapshot);
    }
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
        "\n  {:<17}  {:>5}  {:>10}  {:>7}  {:>9}  {:<8}  {:>10}  {:<22}  NAME",
        "BSSID", "MHZ", "SIGNAL", "AGE", "WIDTH", "WI-FI", "MAX RATE", "SECURITY"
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
        let summary = Summary::new(&decode(&o.elements), o.frequency_mhz, o.capability);
        let text = |value: Option<String>| value.unwrap_or("n/a".into());
        println!(
            "{} {bssid:<17}  {:>5}  {signal:>10}  {age:>7}  {:>9}  {:<8}  {:>10}  {:<22}  {}",
            if o.associated { '*' } else { ' ' },
            o.frequency_mhz,
            text(summary.channel.map(|c| c.width.to_string())),
            text(summary.generation.map(|g| g.to_string())),
            text(summary.max_rate_mbps.map(|r| format!("{r:.0} Mbit/s"))),
            summary.security,
            summary
                .ssid
                .map_or("(no valid name)".into(), |s| s.to_string()),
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

fn print_samples(snapshot: &Snapshot) {
    for (index, o) in snapshot.observations.iter().enumerate() {
        println!(
            "= live {index}\nfrequency {}\ncapability {:04x}",
            o.frequency_mhz,
            o.capability.unwrap_or_default()
        );
        println!(
            "{}\n",
            o.elements
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
    }
}
