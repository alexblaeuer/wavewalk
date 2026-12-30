// SPDX-License-Identifier: GPL-3.0-or-later

//! Scans once and prints a table.
//!
//! `scan [INTERFACE | FILE.pcap | FILE.pcapng] [--no-refresh] [--samples]`. Without a name it takes the
//! first managed interface. `--samples` prints the raw elements instead, in
//! the form that `tools/compare-wireshark.py` reads.
//!
//! The output holds real network names. Do not commit it.

use std::{
    path::Path,
    process::ExitCode,
    time::{Duration, SystemTime},
};

use wavewalk_core::{Limits, NetworkList, Signal, Snapshot};
use wavewalk_source::{
    CaptureSource, InterfaceMode, Nl80211Source, Refresh, ScanSource, SourceError, list_interfaces,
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

    if let Some(file) = wanted.as_deref().map(Path::new)
        && file
            .extension()
            .is_some_and(|e| e == "pcap" || e == "pcapng")
    {
        return read_file(file);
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
            Ok(Refresh::Completed { channels: None } | Refresh::EndOfData) => {
                eprintln!("Scan finished.")
            }
            Ok(Refresh::Aborted) => eprintln!("The scan was cancelled. Showing known results."),
            Ok(Refresh::TimedOut) => eprintln!("No scan finished in time. Showing known results."),
            Err(error) => eprintln!("{error}"),
        }
    }
    let snapshot = source.snapshot()?;
    if samples {
        print_samples(&snapshot);
    } else {
        let reports_statistics = !snapshot.surveys.is_empty();
        let now = snapshot.taken_at;
        let mut list = NetworkList::new(Limits::live());
        list.update(snapshot);
        print(&list, now);
        if !reports_statistics {
            println!("Channel statistics: not reported by this adapter.");
        }
    }
    Ok(())
}

fn read_file(path: &Path) -> Result<(), SourceError> {
    let mut source = CaptureSource::open(path)?;
    let mut list = NetworkList::new(Limits::file());
    let mut end = SystemTime::UNIX_EPOCH;
    while source.refresh(Duration::MAX)? != Refresh::EndOfData {
        let snapshot = source.snapshot()?;
        end = snapshot.taken_at;
        list.update(snapshot);
    }
    println!("From a file, not live. Ages are relative to its end.");
    if source.is_incomplete() {
        println!("The file is damaged or cut off. This is what could be read.");
    }
    print(&list, end);
    Ok(())
}

fn print(list: &NetworkList, now: SystemTime) {
    let mut networks: Vec<_> = list.iter().collect();
    let strength = |signal: Option<Signal>| signal.and_then(Signal::dbm).unwrap_or(f64::MIN);
    networks.sort_by(|a, b| strength(b.signal).total_cmp(&strength(a.signal)));
    println!(
        "\n  {:<17}  {:>5}  {:>8}  {:>7}  {:>7}  {:>9}  {:<8}  {:>11}  {:<22}  {:<20}  NAME",
        "BSSID", "MHZ", "SIGNAL", "SNR", "AGE", "WIDTH", "WI-FI", "MAX RATE", "SECURITY", "VENDOR"
    );
    let text = |value: Option<String>| value.unwrap_or("n/a".into());
    for n in networks {
        let signal = n.signal.map(|s| match s {
            Signal::Mbm(mbm) => format!("{:.0} dBm", f64::from(mbm) / 100.0),
            Signal::Unitless(value) => format!("{value}/100"),
        });
        let age = now.duration_since(n.last_seen).unwrap_or_default();
        println!(
            "{} {}  {:>5}  {:>8}  {:>7}  {:>5.1} s  {:>9}  {:<8}  {:>11}  {:<22}  {:<20.20}  {}",
            if n.associated { '*' } else { ' ' },
            n.bssid,
            text(n.frequency_mhz.map(|f| f.to_string())),
            text(signal),
            text(n.snr_db().map(|s| format!("{s:.0} dB"))),
            age.as_secs_f64(),
            text(n.summary.channel.map(|c| c.width.to_string())),
            text(n.summary.generation.map(|g| g.to_string())),
            text(n.summary.max_rate_mbps.map(|r| format!("{r:.0} Mbit/s"))),
            n.summary.security,
            n.vendor.unwrap_or("unknown"),
            n.ssid().map_or("(no valid name)".into(), |s| s.to_string()),
        );
    }
    println!(
        "\n{} networks, {} damaged entries skipped. * = connected",
        list.len(),
        list.skipped()
    );
    for s in list.surveys() {
        let show = |value: Option<String>| value.unwrap_or("not reported".into());
        println!(
            "  {:>5} MHz  noise {}, active {}, busy {}",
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
            o.frequency_mhz.unwrap_or_default(),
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
