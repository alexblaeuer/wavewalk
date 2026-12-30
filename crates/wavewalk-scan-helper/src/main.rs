// SPDX-License-Identifier: GPL-3.0-or-later

//! `wavewalk-scan-helper INTERFACE` starts one scan and exits, without waiting
//! for the scan to finish.
//!
//! This is the only part of Wavewalk that may hold `cap_net_admin`. Any local
//! user can run it, so it does nothing else and trusts nothing it is given.
//!
//! Exit codes: 0 scan started, 1 other failure, 2 wrong usage, 3 no such
//! interface, 4 permission denied, 5 a scan is already running, 6 the
//! interface is down (Wi-Fi may be off).

use std::{
    fs,
    io::{self, ErrorKind},
    process::ExitCode,
};

use futures::TryStreamExt;
use wl_nl80211::{Nl80211Error, Nl80211Scan};

/// `IFNAMSIZ` without the final zero.
const NAME_MAX: usize = 15;

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let (Some(name), None) = (arguments.next(), arguments.next()) else {
        return fail(2, "usage: wavewalk-scan-helper INTERFACE");
    };
    if !is_interface_name(&name) {
        return fail(2, "not a valid interface name");
    }
    let Some(index) = interface_index(&name) else {
        return fail(3, "no such interface");
    };
    match trigger_scan(index) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(exit_code(error.kind()), &error.to_string()),
    }
}

fn fail(code: u8, message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::from(code)
}

fn exit_code(kind: ErrorKind) -> u8 {
    match kind {
        ErrorKind::PermissionDenied => 4,
        ErrorKind::ResourceBusy => 5,
        ErrorKind::NetworkDown => 6,
        _ => 1,
    }
}

/// The name becomes part of a path, so it must not be able to leave its folder.
fn is_interface_name(name: &str) -> bool {
    (1..=NAME_MAX).contains(&name.len())
        && name != "."
        && name != ".."
        && name.bytes().all(|b| b.is_ascii_graphic() && b != b'/')
}

fn interface_index(name: &str) -> Option<u32> {
    fs::read_to_string(format!("/sys/class/net/{name}/ifindex"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn trigger_scan(index: u32) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (connection, handle, _) = wl_nl80211::new_connection()?;
        tokio::spawn(connection);
        let scan = Nl80211Scan::new(index).build();
        let reply = handle.scan().trigger(scan).execute().await;
        match reply.try_collect::<Vec<_>>().await {
            Ok(_) => Ok(()),
            Err(Nl80211Error::NetlinkError(message)) => Err(message.to_io()),
            Err(other) => Err(io::Error::other(other.to_string())),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_plain_names() {
        for good in ["wlan0", "wlp0s20f3", "wlx00c0caabcdef"] {
            assert!(is_interface_name(good), "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "../wlan0",
            "a/b",
            "wlan 0",
            "wlan0\n",
            "wlän0",
            "sixteen-letters-",
        ] {
            assert!(!is_interface_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn unknown_interface_has_no_index() {
        assert_eq!(interface_index("wavewalk-none"), None);
    }
}
