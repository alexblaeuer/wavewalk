// SPDX-License-Identifier: GPL-3.0-or-later

//! Where Wavewalk gets its Wi-Fi data from.
//!
//! Everything enters the program through [`ScanSource`]. Release 1 reads the
//! kernel's results through nl80211 ([`Nl80211Source`]) and asks
//! NetworkManager to refresh them, or reads capture files
//! ([`CaptureSource`]). [`MockSource`] invents data for tests.

mod adapter;
mod capture;
mod error;
mod frame;
mod mock;
mod network_manager;
mod nl80211;
mod rfkill;

use std::time::Duration;

use wavewalk_core::Snapshot;

pub use adapter::{Adapter, AdapterBand, Bus, list_adapters};
pub use capture::CaptureSource;
pub use error::SourceError;
pub use mock::MockSource;
pub use nl80211::{Interface, InterfaceMode, Nl80211Source, ScanEvent, list_interfaces};

/// A place that observations of networks come from.
///
/// Refreshing and reading are separate on purpose. They need different
/// permissions, and a refused refresh must not cost the caller the results
/// that already exist.
///
/// Calls block, so use a source from a worker thread, never from the
/// interface thread.
pub trait ScanSource: Send {
    /// Whether the data is live or from a file. Always show this.
    fn kind(&self) -> SourceKind;

    /// Asks for new data and waits until it is there, up to `timeout`.
    fn refresh(&mut self, timeout: Duration) -> Result<Refresh, SourceError>;

    /// Reads what is known now. Works even when [`Self::refresh`] does not.
    /// A file is delivered in parts, one per refresh.
    fn snapshot(&mut self) -> Result<Snapshot, SourceError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Live,
    File,
    /// Invented data for tests and demonstrations.
    Mock,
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
    /// The file has been read to its end. The snapshot is empty now.
    EndOfData,
}
