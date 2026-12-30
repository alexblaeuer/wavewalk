// SPDX-License-Identifier: GPL-3.0-or-later

/// Why a source could not do what was asked. The texts are meant for users.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error(
        "No Wi-Fi adapter found. Check that it is plugged in and that Linux has a driver for it."
    )]
    NoAdapter,

    #[error("There is no Wi-Fi adapter named “{0}”.")]
    UnknownInterface(String),

    #[error("Wi-Fi is turned off. Turn it on in the system settings to scan.")]
    WifiOff,

    #[error("Wi-Fi is turned off by a hardware switch or key. Turn it on there to scan.")]
    WifiOffByHardware,

    #[error(
        "NetworkManager is not running, so Wavewalk cannot ask for a new scan. Existing results can still be read."
    )]
    NetworkManagerMissing,

    #[error(
        "NetworkManager does not manage “{0}”, so it cannot scan with it. Existing results can still be read."
    )]
    NotManaged(String),

    #[error("Permission denied: this user may not {0}.")]
    PermissionDenied(&'static str),

    #[error("NetworkManager refused to scan: {0}")]
    ScanRefused(String),

    #[error("Could not talk to the system message bus (D-Bus): {0}")]
    Bus(String),

    #[error("Could not talk to the Linux Wi-Fi interface (nl80211): {0}")]
    Netlink(String),

    #[error("Could not read the file: {0}")]
    File(String),

    #[error("This is not a PCAP or PCAPNG capture file.")]
    NotACapture,

    #[error(
        "The capture holds no 802.11 packets (link type {0}). Record it in monitor mode, so that it has link type 105 or 127."
    )]
    NoWifiPackets(u32),
}
