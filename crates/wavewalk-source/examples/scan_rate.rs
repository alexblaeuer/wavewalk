// SPDX-License-Identifier: GPL-3.0-or-later

//! Measures how often NetworkManager really scans when asked every 2, 5 and
//! 10 seconds. Prints no network names.
//!
//! `scan_rate INTERFACE [SECONDS PER ROUND]`

use std::time::{Duration, Instant};

use wavewalk_source::{Nl80211Source, ScanEvent, SourceError};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1);
    let name = arguments.next().ok_or("name an interface")?;
    let length = Duration::from_secs(arguments.next().map_or(Ok(40), |s| s.parse())?);
    let mut source = Nl80211Source::open(&name)?;

    for seconds in [2, 5, 10] {
        println!("Asking every {seconds} s:");
        round(&mut source, Duration::from_secs(seconds), length)?;
    }
    Ok(())
}

fn round(
    source: &mut Nl80211Source,
    interval: Duration,
    length: Duration,
) -> Result<(), SourceError> {
    while source.next_scan_event(Duration::ZERO)?.is_some() {}
    let begin = Instant::now();
    let end = begin + length;
    let mut next_request = begin;
    let (mut asked, mut refused, mut finished) = (0, 0, 0);
    let mut started = None;
    while Instant::now() < end {
        if Instant::now() >= next_request {
            next_request += interval;
            asked += 1;
            if let Err(error) = source.request_scan() {
                refused += 1;
                println!("  {:6.1} s  {error}", begin.elapsed().as_secs_f64());
            }
        }
        let wait = next_request
            .min(end)
            .saturating_duration_since(Instant::now());
        let event = source.next_scan_event(wait)?;
        let at = begin.elapsed().as_secs_f64();
        match event {
            Some(ScanEvent::Started) => started = Some(Instant::now()),
            Some(ScanEvent::Finished { channels }) => {
                finished += 1;
                let took = started.take().map_or("?".into(), |s: Instant| {
                    format!("{:.1}", s.elapsed().as_secs_f64())
                });
                println!("  {at:6.1} s  finished, took {took} s, channels: {channels:?}");
            }
            Some(ScanEvent::Aborted) => println!("  {at:6.1} s  aborted"),
            None => {}
        }
    }
    println!(
        "  = asked {asked}, refused {refused}, finished {finished} in {} s",
        length.as_secs()
    );
    Ok(())
}
