// SPDX-License-Identifier: GPL-3.0-or-later

//! Tells whether Wi-Fi is switched off, without needing NetworkManager.

use std::{fs, path::Path};

use crate::SourceError;

/// Fails if the adapter of `interface` is switched off. When the state cannot
/// be read, it is taken as on: the scan itself then reports any problem.
pub fn check(interface: &str) -> Result<(), SourceError> {
    check_in(Path::new("/sys/class/net"), interface)
}

fn check_in(net: &Path, interface: &str) -> Result<(), SourceError> {
    let Ok(entries) = fs::read_dir(net.join(interface).join("phy80211")) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("rfkill") {
            continue;
        }
        let is_set = |file: &str| {
            fs::read_to_string(entry.path().join(file)).is_ok_and(|text| text.trim() == "1")
        };
        if is_set("hard") {
            return Err(SourceError::WifiOffByHardware);
        }
        if is_set("soft") {
            return Err(SourceError::WifiOff);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(test: &str, soft: &str, hard: &str) -> Result<(), SourceError> {
        let net =
            std::env::temp_dir().join(format!("wavewalk-rfkill-{}-{test}", std::process::id()));
        let dir = net.join("wlan0/phy80211/rfkill7");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("soft"), soft).unwrap();
        fs::write(dir.join("hard"), hard).unwrap();
        let result = check_in(&net, "wlan0");
        fs::remove_dir_all(&net).unwrap();
        result
    }

    #[test]
    fn reads_the_switches() {
        assert_eq!(state("on", "0\n", "0\n"), Ok(()));
        assert_eq!(state("soft", "1\n", "0\n"), Err(SourceError::WifiOff));
        assert_eq!(
            state("hard", "1\n", "1\n"),
            Err(SourceError::WifiOffByHardware)
        );
    }

    #[test]
    fn unknown_state_counts_as_on() {
        assert_eq!(check_in(Path::new("/nonexistent"), "wlan0"), Ok(()));
    }
}
