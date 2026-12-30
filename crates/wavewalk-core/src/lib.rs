// SPDX-License-Identifier: GPL-3.0-or-later

//! The network model: what sources deliver, merged over time.
//!
//! No input or output happens here. Values that may be missing are `Option`,
//! and `None` always means "not reported".

mod network;
mod observation;
mod vendor;

pub use network::{Changes, Limits, Network, NetworkList, Sample, State};
pub use observation::{Bssid, ChannelSurvey, ElementsFrom, Observation, Signal, Snapshot};
pub use vendor::vendor;
