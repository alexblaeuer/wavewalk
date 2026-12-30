// SPDX-License-Identifier: GPL-3.0-or-later

//! The network model: what sources deliver, merged over time.
//!
//! No input or output happens here. Values that may be missing are `Option`,
//! and `None` always means "not reported".

mod export;
mod field;
mod filter;
mod group;
mod network;
mod observation;
mod row;
mod spectrum;
mod vendor;

pub use export::{history_csv, table_csv};
pub use field::{Field, Kind, Value};
pub use filter::{Condition, Filter, Match, Operand, Operator, QuickFilters};
pub use group::{AccessPoints, Group, GroupKey, Grouping, Totals};
pub use network::{Changes, Limits, Network, NetworkList, Sample, State};
pub use observation::{Bssid, ChannelSurvey, ElementsFrom, Observation, Signal, Snapshot};
pub use row::{Row, SecurityClass, normalize};
pub use spectrum::{band_range, channels, occupied};
pub use vendor::vendor;
