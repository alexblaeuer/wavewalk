// SPDX-License-Identifier: GPL-3.0-or-later

//! Decodes the information elements that access points advertise.
//!
//! The input comes from strangers. Nothing here panics on it: an element that
//! makes no sense is kept as raw bytes and marked as malformed.
//!
//! [`decode`] gives the elements, [`Summary`] what they mean together.

mod ap_name;
mod details;
mod element;
mod management;
mod phy;
mod reader;
mod security;
mod ssid;
mod summary;
mod wps;

pub use ap_name::{ApName, ApVendor};
pub use details::Detail;
pub use element::{BssLoad, Country, CountryBand, Data, Element, Rate, Tim, decode};
pub use management::{
    ExtendedCapabilities, LinkProfile, MobilityDomain, MultiLink, MultiLinkKind, MultipleBssid,
    Neighbor, NeighborChannel, NonTransmittedBss, ReducedNeighborReport, RmCapabilities,
};
pub use phy::{
    EhtCapabilities, EhtOperation, He6GhzCapabilities, He6GhzOperation, HeCapabilities,
    HeOperation, HtCapabilities, HtOperation, McsMap, SecondaryChannel, VhtCapabilities,
    VhtOperation, WidthInfo,
};
pub use security::{
    AkmSuite, Auth, CipherSuite, OweTransition, Pmf, Rsn, RsnExtension, Security, SecurityMode,
    Suite,
};
pub use ssid::{Ssid, printable};
pub use summary::{Band, Channel, Generation, Summary, Width, channel_number, primary_frequency};
pub use wps::Wps;
