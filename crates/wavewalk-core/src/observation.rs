// SPDX-License-Identifier: GPL-3.0-or-later

//! What a source delivers.

use std::{fmt, time::SystemTime};

/// The address of one network on one radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bssid(pub [u8; 6]);

impl Bssid {
    /// The address was made up, not taken from the vendor's block.
    pub fn is_locally_administered(self) -> bool {
        self.0[0] & 0x02 != 0
    }

    /// An access point never has a group address.
    pub fn is_group(self) -> bool {
        self.0[0] & 0x01 != 0
    }
}

impl fmt::Display for Bssid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0.map(|b| format!("{b:02x}")).join(":"))
    }
}

/// Everything a source has to tell at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// For files, the time of the last packet that was read.
    pub taken_at: SystemTime,
    pub observations: Vec<Observation>,
    /// Channel statistics. Empty when none are reported.
    pub surveys: Vec<ChannelSurvey>,
    /// Entries that were damaged and left out.
    pub skipped: usize,
}

/// One network as heard at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub bssid: Bssid,
    pub frequency_mhz: Option<u32>,
    pub signal: Option<Signal>,
    pub noise_dbm: Option<i8>,
    pub seen_at: Option<SystemTime>,
    /// This computer is connected to it.
    pub associated: bool,
    pub beacon_interval_tu: Option<u16>,
    /// The raw capability field.
    pub capability: Option<u16>,
    /// Raw information elements.
    pub elements: Vec<u8>,
    pub elements_from: ElementsFrom,
    /// Raw elements of the last beacon, if `elements` may be from another
    /// kind of frame.
    pub beacon_elements: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementsFrom {
    Beacon,
    /// An answer to a client. It may tell the name of a hidden network.
    ProbeResponse,
    /// The kernel does not say.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Hundredths of a dBm, as the kernel reports it.
    Mbm(i32),
    /// 0 to 100 without a defined unit. Must not be shown as dBm.
    Unitless(u8),
}

impl Signal {
    pub fn dbm(self) -> Option<f64> {
        match self {
            Self::Mbm(mbm) => Some(f64::from(mbm) / 100.0),
            Self::Unitless(_) => None,
        }
    }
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
