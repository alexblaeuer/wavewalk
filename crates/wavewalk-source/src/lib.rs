// SPDX-License-Identifier: GPL-3.0-or-later

//! Where Wavewalk gets its Wi-Fi data from.
//!
//! Everything enters the program through [`ScanSource`]. Release 1 reads the
//! kernel's results through nl80211 ([`Nl80211Source`]) and asks
//! NetworkManager to refresh them.

mod error;
mod network_manager;
mod nl80211;
mod rfkill;
mod ssid;

use std::time::{Duration, SystemTime};

pub use error::SourceError;
pub use nl80211::{Interface, InterfaceMode, Nl80211Source, ScanEvent, list_interfaces};
pub use ssid::Ssid;

/// A place that observations of networks come from.
///
/// Refreshing and reading are separate on purpose. They need different
/// permissions, and a refused refresh must not cost the caller the results
/// that already exist.
///
/// Calls block, so use a source from a worker thread, never from the
/// interface thread.
pub trait ScanSource: Send {
    /// Whether the data is live or from a file.
    fn kind(&self) -> SourceKind;

    /// Asks for new data and waits until it is there, up to `timeout`.
    fn refresh(&mut self, timeout: Duration) -> Result<Refresh, SourceError>;

    /// Reads what is known now. Works even when [`Self::refresh`] does not.
    fn snapshot(&mut self) -> Result<Snapshot, SourceError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Live,
    File,
}

/// How a refresh ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// New results are ready. `channels` is the number of channels scanned,
    /// if known: 1 or 2 means a partial scan, for example for roaming.
    Completed { channels: Option<usize> },
    /// The scan was started but cancelled by the driver or another program.
    Aborted,
    /// The request was accepted, but no scan finished in time.
    TimedOut,
}

/// Everything a source knows at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub taken_at: SystemTime,
    pub observations: Vec<Observation>,
    /// Channel statistics. Empty when the driver reports none.
    pub surveys: Vec<ChannelSurvey>,
    /// Entries that were damaged and left out.
    pub skipped: usize,
}

/// One access point (BSS) as last heard by the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub bssid: [u8; 6],
    pub frequency_mhz: u32,
    pub signal: Option<Signal>,
    /// How long before [`Snapshot::taken_at`] it was last heard.
    pub age: Option<Duration>,
    /// This computer is connected to it.
    pub associated: bool,
    pub beacon_interval_tu: Option<u16>,
    /// The raw capability field.
    pub capability: Option<u16>,
    /// Raw information elements from the latest beacon or probe response.
    pub elements: Vec<u8>,
    /// Raw information elements from the latest beacon, if one was heard.
    pub beacon_elements: Option<Vec<u8>>,
}

impl Observation {
    /// The network name, or `None` if no valid name element was sent.
    pub fn ssid(&self) -> Option<Ssid> {
        Ssid::from_elements(&self.elements)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Hundredths of a dBm, as the kernel reports it.
    Mbm(i32),
    /// 0 to 100 without a defined unit. Must not be shown as dBm.
    Unitless(u8),
}

/// Statistics of the adapter for one channel. Counters only grow, so
/// utilization is the change between two readings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSurvey {
    pub frequency_mhz: u32,
    pub noise_dbm: Option<i8>,
    pub active_ms: Option<u64>,
    pub busy_ms: Option<u64>,
}
