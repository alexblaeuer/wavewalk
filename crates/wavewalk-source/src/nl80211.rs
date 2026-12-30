// SPDX-License-Identifier: GPL-3.0-or-later

//! Live data from the Linux kernel, read as a normal user.

use std::{
    fmt,
    pin::pin,
    time::{Duration, Instant, SystemTime},
};

use futures::{StreamExt, TryStream, TryStreamExt, stream::BoxStream};
use tokio::runtime::Runtime;
use wl_nl80211::{
    Nl80211Attr, Nl80211BssInfo, Nl80211Command, Nl80211Error, Nl80211Handle, Nl80211InterfaceType,
    Nl80211Message, Nl80211MulticastGroup, Nl80211Survey, Nl80211SurveyInfo,
    packet_core::NetlinkPayload, packet_generic::GenlMessage,
};

use wavewalk_core::{Bssid, ChannelSurvey, ElementsFrom, Observation, Signal, Snapshot};

use crate::{
    Refresh, ScanSource, SourceError, SourceKind, network_manager::NetworkManager, rfkill,
};

/// `NL80211_BSS_STATUS_ASSOCIATED`
const STATUS_ASSOCIATED: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub index: u32,
    pub name: String,
    pub mode: InterfaceMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceMode {
    /// The normal mode of a client.
    Managed,
    AccessPoint,
    Monitor,
    Other,
}

impl fmt::Display for InterfaceMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Managed => "managed",
            Self::AccessPoint => "access point",
            Self::Monitor => "monitor",
            Self::Other => "other",
        })
    }
}

/// Something the kernel announced about scans on the interface. It also
/// announces scans that other programs asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanEvent {
    Started,
    Finished { channels: Option<usize> },
    Aborted,
}

/// Lists the Wi-Fi interfaces. Fails with [`SourceError::NoAdapter`] if there
/// are none.
pub fn list_interfaces() -> Result<Vec<Interface>, SourceError> {
    runtime()?.block_on(async {
        let (connection, handle, _) = wl_nl80211::new_connection().map_err(io_error)?;
        tokio::spawn(connection);
        interfaces(&handle).await
    })
}

/// Reads the kernel's scan results for one interface, and asks NetworkManager
/// for new ones.
pub struct Nl80211Source {
    interface: Interface,
    handle: Nl80211Handle,
    events: BoxStream<'static, ScanEvent>,
    /// Connected on first use, and again after a failure.
    network_manager: Option<NetworkManager>,
    // Last, so that it outlives the connections that run on it.
    runtime: Runtime,
}

impl Nl80211Source {
    pub fn open(name: &str) -> Result<Self, SourceError> {
        let runtime = runtime()?;
        let (interface, handle, events) = runtime.block_on(async {
            let (connection, handle, _) = wl_nl80211::new_connection().map_err(io_error)?;
            tokio::spawn(connection);
            let interface = interfaces(&handle)
                .await?
                .into_iter()
                .find(|i| i.name == name)
                .ok_or_else(|| SourceError::UnknownInterface(name.to_owned()))?;

            let (connection, _, messages) =
                wl_nl80211::new_multicast_connection(&[Nl80211MulticastGroup::Scan])
                    .map_err(io_error)?;
            tokio::spawn(connection);
            let index = interface.index;
            let events = messages.filter_map(move |(message, _)| {
                let event = match message.payload {
                    NetlinkPayload::InnerMessage(raw) => raw
                        .parse_into_genlmsg::<Nl80211Message>()
                        .ok()
                        .and_then(|m| scan_event(&m.payload, index)),
                    _ => None,
                };
                std::future::ready(event)
            });
            Ok((interface, handle, events.boxed()))
        })?;
        Ok(Self {
            interface,
            handle,
            events,
            network_manager: None,
            runtime,
        })
    }

    pub fn interface(&self) -> &Interface {
        &self.interface
    }

    /// Asks NetworkManager to scan and returns once it has accepted. It may
    /// start the scan later, or not at all.
    pub fn request_scan(&mut self) -> Result<(), SourceError> {
        rfkill::check(&self.interface.name)?;
        self.runtime.block_on(async {
            let manager = match self.network_manager.take() {
                Some(manager) => manager,
                None => NetworkManager::connect().await?,
            };
            let result = manager.request_scan(&self.interface.name).await;
            if !matches!(result, Err(SourceError::Bus(_))) {
                self.network_manager = Some(manager);
            }
            result
        })
    }

    /// Waits for the next announcement about a scan. `None` after `timeout`.
    pub fn next_scan_event(&mut self, timeout: Duration) -> Result<Option<ScanEvent>, SourceError> {
        self.runtime.block_on(async {
            match tokio::time::timeout(timeout, self.events.next()).await {
                Ok(Some(event)) => Ok(Some(event)),
                Ok(None) => Err(SourceError::Netlink("the event connection closed".into())),
                Err(_) => Ok(None),
            }
        })
    }
}

impl ScanSource for Nl80211Source {
    fn kind(&self) -> SourceKind {
        SourceKind::Live
    }

    fn refresh(&mut self, timeout: Duration) -> Result<Refresh, SourceError> {
        let deadline = Instant::now() + timeout;
        // Forget announcements about earlier scans.
        while self.next_scan_event(Duration::ZERO)?.is_some() {}
        self.request_scan()?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next_scan_event(left)? {
                Some(ScanEvent::Started) => {}
                Some(ScanEvent::Finished { channels }) => {
                    return Ok(Refresh::Completed { channels });
                }
                Some(ScanEvent::Aborted) => return Ok(Refresh::Aborted),
                None => return Ok(Refresh::TimedOut),
            }
        }
    }

    fn snapshot(&mut self) -> Result<Snapshot, SourceError> {
        let index = self.interface.index;
        self.runtime.block_on(async {
            let dump = self.handle.scan().dump(index).execute().await;
            let taken_at = SystemTime::now();
            let (messages, mut skipped) = collect(dump).await?;
            let mut observations = Vec::new();
            for attribute in messages.into_iter().flat_map(|m| m.attributes) {
                if let Nl80211Attr::Bss(info) = attribute {
                    match observation(info, taken_at) {
                        Some(observation) => observations.push(observation),
                        None => skipped += 1,
                    }
                }
            }

            // Statistics are an extra. Not every driver has them, so their
            // absence must not cost the caller the scan results.
            let attributes = Nl80211Survey::new(index).build();
            let dump = self.handle.survey().dump(attributes).execute().await;
            let surveys = match collect(dump).await {
                Ok((messages, _)) => messages
                    .into_iter()
                    .flat_map(|m| m.attributes)
                    .filter_map(|a| match a {
                        Nl80211Attr::SurveyInfo(info) => survey(&info),
                        _ => None,
                    })
                    .collect(),
                Err(_) => Vec::new(),
            };

            Ok(Snapshot {
                taken_at,
                observations,
                surveys,
                skipped,
            })
        })
    }
}

pub(crate) fn runtime() -> Result<Runtime, SourceError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(io_error)
}

pub(crate) fn io_error(error: std::io::Error) -> SourceError {
    SourceError::Netlink(error.to_string())
}

fn netlink_error(error: Nl80211Error) -> SourceError {
    match error {
        Nl80211Error::NetlinkError(message) => {
            let error = message.to_io();
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                SourceError::PermissionDenied("read Wi-Fi data from the kernel")
            } else {
                io_error(error)
            }
        }
        other => SourceError::Netlink(other.to_string()),
    }
}

/// Reads a whole reply. Messages that cannot be decoded are counted, not
/// fatal: one damaged entry must not hide the others.
async fn collect(
    reply: impl TryStream<Ok = GenlMessage<Nl80211Message>, Error = Nl80211Error>,
) -> Result<(Vec<Nl80211Message>, usize), SourceError> {
    let mut reply = pin!(reply.into_stream());
    let mut messages = Vec::new();
    let mut damaged = 0;
    while let Some(message) = reply.next().await {
        match message {
            Ok(message) => messages.push(message.payload),
            // The crate reports undecodable messages as `Bug`.
            Err(Nl80211Error::Bug(_) | Nl80211Error::DecodeFailed(_)) => damaged += 1,
            Err(error) => return Err(netlink_error(error)),
        }
    }
    Ok((messages, damaged))
}

pub(crate) async fn interfaces(handle: &Nl80211Handle) -> Result<Vec<Interface>, SourceError> {
    let reply = handle.interface().get(Vec::new()).execute().await;
    let (messages, _) = match collect(reply).await {
        Ok(reply) => reply,
        // Without any Wi-Fi driver, the kernel has no nl80211 at all.
        Err(SourceError::Netlink(_)) if !std::path::Path::new("/sys/class/ieee80211").exists() => {
            return Err(SourceError::NoAdapter);
        }
        Err(error) => return Err(error),
    };
    interfaces_in(&messages)
}

fn interfaces_in(messages: &[Nl80211Message]) -> Result<Vec<Interface>, SourceError> {
    let mut found: Vec<_> = messages
        .iter()
        .filter_map(|m| interface(&m.attributes))
        .collect();
    if found.is_empty() {
        return Err(SourceError::NoAdapter);
    }
    found.sort_by_key(|i| i.index);
    Ok(found)
}

/// `None` for devices that are not network interfaces, such as Wi-Fi Direct.
fn interface(attributes: &[Nl80211Attr]) -> Option<Interface> {
    let (mut index, mut name, mut mode) = (None, None, InterfaceMode::Other);
    for attribute in attributes {
        match attribute {
            Nl80211Attr::IfIndex(value) => index = Some(*value),
            Nl80211Attr::IfName(value) => name = Some(value.clone()),
            Nl80211Attr::IfType(value) => {
                mode = match value {
                    Nl80211InterfaceType::Station => InterfaceMode::Managed,
                    Nl80211InterfaceType::Ap => InterfaceMode::AccessPoint,
                    Nl80211InterfaceType::Monitor => InterfaceMode::Monitor,
                    _ => InterfaceMode::Other,
                }
            }
            _ => {}
        }
    }
    Some(Interface {
        index: index?,
        name: name?,
        mode,
    })
}

/// `None` if the message is about another interface or not about scans.
fn scan_event(message: &Nl80211Message, index: u32) -> Option<ScanEvent> {
    if !message.attributes.contains(&Nl80211Attr::IfIndex(index)) {
        return None;
    }
    match message.cmd {
        Nl80211Command::TriggerScan => Some(ScanEvent::Started),
        Nl80211Command::ScanAborted => Some(ScanEvent::Aborted),
        Nl80211Command::NewScanResults => Some(ScanEvent::Finished {
            channels: message.attributes.iter().find_map(|a| match a {
                Nl80211Attr::ScanFrequencies(list) => Some(list.len()),
                _ => None,
            }),
        }),
        _ => None,
    }
}

/// `None` if the entry lacks what identifies a network.
fn observation(info: Vec<Nl80211BssInfo>, taken_at: SystemTime) -> Option<Observation> {
    let mut bssid = None;
    let mut result = Observation {
        bssid: Bssid([0; 6]),
        frequency_mhz: None,
        signal: None,
        noise_dbm: None,
        seen_at: None,
        associated: false,
        beacon_interval_tu: None,
        capability: None,
        elements: Vec::new(),
        elements_from: ElementsFrom::Unknown,
        beacon_elements: None,
    };
    for item in info {
        match item {
            Nl80211BssInfo::Bssid(value) => bssid = Some(value),
            Nl80211BssInfo::Frequency(value) => result.frequency_mhz = Some(value),
            Nl80211BssInfo::SignalMbm(value) => result.signal = Some(Signal::Mbm(value)),
            Nl80211BssInfo::SignalUnspec(value) => result.signal = Some(Signal::Unitless(value)),
            Nl80211BssInfo::SeenMsAgo(value) => {
                result.seen_at = taken_at.checked_sub(Duration::from_millis(value.into()));
            }
            Nl80211BssInfo::Status(value) => result.associated = value == STATUS_ASSOCIATED,
            Nl80211BssInfo::BeaconInterval(value) => result.beacon_interval_tu = Some(value),
            Nl80211BssInfo::Capability(value) => result.capability = Some(value.bits()),
            Nl80211BssInfo::RawInformationElements(value) => result.elements = value,
            Nl80211BssInfo::RawBeaconInformationElements(value) => {
                result.beacon_elements = Some(value);
            }
            _ => {}
        }
    }
    result.bssid = Bssid(bssid?);
    result.frequency_mhz?;
    Some(result)
}

fn survey(info: &[Nl80211SurveyInfo]) -> Option<ChannelSurvey> {
    let mut frequency = None;
    let (mut noise_dbm, mut active_ms, mut busy_ms) = (None, None, None);
    for item in info {
        match item {
            Nl80211SurveyInfo::Frequency(value) => frequency = Some(*value),
            Nl80211SurveyInfo::Noise(value) => noise_dbm = Some(*value),
            Nl80211SurveyInfo::ActiveTime(value) => active_ms = Some(*value),
            Nl80211SurveyInfo::BusyTime(value) => busy_ms = Some(*value),
            _ => {}
        }
    }
    Some(ChannelSurvey {
        frequency_mhz: frequency?,
        noise_dbm,
        active_ms,
        busy_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BSSID: [u8; 6] = [0x02, 0, 0, 0, 0, 1];

    #[test]
    fn full_entry() {
        let seen = observation(
            vec![
                Nl80211BssInfo::Bssid(BSSID),
                Nl80211BssInfo::Frequency(5180),
                Nl80211BssInfo::SignalMbm(-6500),
                Nl80211BssInfo::SeenMsAgo(1500),
                Nl80211BssInfo::Status(STATUS_ASSOCIATED),
                Nl80211BssInfo::RawInformationElements(b"\x00\x04Home".to_vec()),
            ],
            SystemTime::UNIX_EPOCH + Duration::from_secs(9),
        )
        .unwrap();
        assert_eq!(seen.bssid, Bssid(BSSID));
        assert_eq!(seen.frequency_mhz, Some(5180));
        assert_eq!(seen.signal, Some(Signal::Mbm(-6500)));
        assert_eq!(
            seen.seen_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_millis(7500))
        );
        assert!(seen.associated);
        assert_eq!(seen.elements, b"\x00\x04Home");
    }

    #[test]
    fn missing_values_stay_missing() {
        let seen = observation(
            vec![
                Nl80211BssInfo::Bssid(BSSID),
                Nl80211BssInfo::Frequency(2412),
            ],
            SystemTime::now(),
        )
        .unwrap();
        assert_eq!(
            (seen.signal, seen.seen_at, seen.capability),
            (None, None, None)
        );
        assert!(!seen.associated);
        assert!(seen.elements.is_empty());
    }

    #[test]
    fn entry_without_identity_is_rejected() {
        assert_eq!(
            observation(vec![Nl80211BssInfo::Bssid(BSSID)], SystemTime::now()),
            None
        );
        assert_eq!(
            observation(vec![Nl80211BssInfo::Frequency(2412)], SystemTime::now()),
            None
        );
    }

    #[test]
    fn survey_keeps_unreported_values_apart_from_zero() {
        let channel = survey(&[
            Nl80211SurveyInfo::Frequency(2412),
            Nl80211SurveyInfo::BusyTime(0),
        ])
        .unwrap();
        assert_eq!(channel.busy_ms, Some(0));
        assert_eq!((channel.active_ms, channel.noise_dbm), (None, None));
        assert_eq!(survey(&[Nl80211SurveyInfo::Noise(-90)]), None);
    }

    #[test]
    fn events_of_other_interfaces_are_ignored() {
        let message = |cmd, index| Nl80211Message {
            cmd,
            attributes: vec![
                Nl80211Attr::IfIndex(index),
                Nl80211Attr::ScanFrequencies(vec![2412, 2437]),
            ],
        };
        let finished = message(Nl80211Command::NewScanResults, 3);
        assert_eq!(
            scan_event(&finished, 3),
            Some(ScanEvent::Finished { channels: Some(2) })
        );
        assert_eq!(scan_event(&finished, 4), None);
        assert_eq!(
            scan_event(&message(Nl80211Command::TriggerScan, 3), 3),
            Some(ScanEvent::Started)
        );
        assert_eq!(
            scan_event(&message(Nl80211Command::ScanAborted, 3), 3),
            Some(ScanEvent::Aborted)
        );
        assert_eq!(scan_event(&message(Nl80211Command::GetScan, 3), 3), None);
    }

    #[test]
    fn devices_without_an_interface_are_left_out() {
        let kind = Nl80211Attr::IfType(Nl80211InterfaceType::P2pDevice);
        assert_eq!(interface(std::slice::from_ref(&kind)), None);
        let only_p2p = Nl80211Message {
            cmd: Nl80211Command::NewInterface,
            attributes: vec![kind],
        };
        assert_eq!(interfaces_in(&[only_p2p]), Err(SourceError::NoAdapter));
        assert_eq!(interfaces_in(&[]), Err(SourceError::NoAdapter));
    }
}
