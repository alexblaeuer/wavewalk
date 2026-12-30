// SPDX-License-Identifier: GPL-3.0-or-later

//! The network model: what sources deliver, merged over time.
//!
//! No input or output happens here. Values that may be missing are `Option`,
//! and `None` always means "not reported".

mod channel_use;
mod export;
mod field;
mod filter;
mod group;
mod insight;
mod network;
mod observation;
mod own_check;
mod row;
mod spectrum;
mod thresholds;
mod utilization;
mod vendor;

pub use channel_use::{
    Beacons, ChannelRule, ChannelUse, NoSuggestion, Occupant, Quietness, Reported, Situation,
    Suggestion,
};
pub use export::{history_csv, table_csv};
pub use field::{Field, Kind, Value};
pub use filter::{Condition, Filter, Match, Operand, Operator, QuickFilters};
pub use group::{AccessPoints, Group, GroupKey, Grouping, Totals};
pub use insight::{Insight, InsightRule, Severity};
pub use network::{Changes, Limits, Network, NetworkList, Sample, State};
pub use observation::{Bssid, ChannelSurvey, ElementsFrom, Observation, Signal, Snapshot};
pub use own_check::{Check, Finding, Outcome, Report};
pub use row::{Row, SecurityClass, normalize};
pub use spectrum::{band_range, channels, occupied};
pub use thresholds::Thresholds;
pub use utilization::Measured;
pub use vendor::vendor;
