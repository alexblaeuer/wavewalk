// SPDX-License-Identifier: GPL-3.0-or-later

//! Asks NetworkManager over D-Bus to scan.

use std::collections::HashMap;

use zbus::{
    Connection, DBusError, OwnedObjectPath, Proxy, Variant,
    proxy::{CacheProperties, MethodFlags},
};

use crate::SourceError;

const SERVICE: &str = "org.freedesktop.NetworkManager";

pub struct NetworkManager {
    bus: Connection,
}

impl NetworkManager {
    pub async fn connect() -> Result<Self, SourceError> {
        let bus = Connection::system()
            .await
            .map_err(|e| SourceError::Bus(e.to_string()))?;
        Ok(Self { bus })
    }

    /// Returns once the request is accepted, not when the scan has finished.
    pub async fn request_scan(&self, interface: &str) -> Result<(), SourceError> {
        let explain = |e| explain(&e, interface);
        let manager = self
            .proxy("/org/freedesktop/NetworkManager", SERVICE)
            .await
            .map_err(explain)?;
        // Never start NetworkManager on a system that does not run it.
        let device: Option<OwnedObjectPath> = manager
            .call_with_flags("GetDeviceByIpIface", MethodFlags::NO_AUTO_START, &interface)
            .await
            .map_err(explain)?;
        let device = device.ok_or_else(|| SourceError::NotManaged(interface.to_owned()))?;

        let wireless = self
            .proxy(
                device.as_str(),
                "org.freedesktop.NetworkManager.Device.Wireless",
            )
            .await
            .map_err(explain)?;
        let options: HashMap<&str, Variant<'_>> = HashMap::new();
        let _: Option<()> = wireless
            .call_with_flags("RequestScan", MethodFlags::NO_AUTO_START, &options)
            .await
            .map_err(explain)?;
        Ok(())
    }

    async fn proxy<'a>(&self, path: &'a str, interface: &'a str) -> zbus::Result<Proxy<'a>> {
        zbus::proxy::Builder::new(&self.bus)
            .destination(SERVICE)
            .path(path)
            .interface(interface)
            .cache_properties(CacheProperties::No)
            .build()
            .await
    }
}

fn explain(error: &zbus::Error, interface: &str) -> SourceError {
    match error {
        zbus::Error::MethodError(name, text, _) => {
            explain_method_error(name.as_str(), text.as_deref().unwrap_or(name), interface)
        }
        // Error replies with a standard D-Bus name arrive in this variant.
        zbus::Error::FDO(error) => explain_method_error(
            error.name().as_str(),
            error.description().unwrap_or_default(),
            interface,
        ),
        other => SourceError::Bus(other.to_string()),
    }
}

fn explain_method_error(name: &str, text: &str, interface: &str) -> SourceError {
    match name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => SourceError::NetworkManagerMissing,
        "org.freedesktop.DBus.Error.AccessDenied"
        | "org.freedesktop.NetworkManager.PermissionDenied"
        | "org.freedesktop.NetworkManager.Device.PermissionDenied" => {
            SourceError::PermissionDenied("ask NetworkManager to scan")
        }
        // The device is unknown, or is known but not handled as Wi-Fi.
        "org.freedesktop.NetworkManager.UnknownDevice"
        | "org.freedesktop.DBus.Error.UnknownMethod"
        | "org.freedesktop.DBus.Error.UnknownInterface" => {
            SourceError::NotManaged(interface.to_owned())
        }
        // No answer, connection lost and similar.
        _ if name.starts_with("org.freedesktop.DBus.Error.") => SourceError::Bus(text.to_owned()),
        _ => SourceError::ScanRefused(text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_errors_are_recognized() {
        let error = zbus::fdo::Error::NameHasNoOwner("no owner".into());
        assert_eq!(
            super::explain(&zbus::Error::FDO(Box::new(error)), "wlan0"),
            SourceError::NetworkManagerMissing
        );
    }

    #[test]
    fn errors_are_explained() {
        let explain = |name| explain_method_error(name, "some text", "wlan0");
        assert_eq!(
            explain("org.freedesktop.DBus.Error.ServiceUnknown"),
            SourceError::NetworkManagerMissing
        );
        assert!(matches!(
            explain("org.freedesktop.NetworkManager.PermissionDenied"),
            SourceError::PermissionDenied(_)
        ));
        assert_eq!(
            explain("org.freedesktop.NetworkManager.UnknownDevice"),
            SourceError::NotManaged("wlan0".into())
        );
        assert_eq!(
            explain("org.freedesktop.NetworkManager.Device.NotAllowed"),
            SourceError::ScanRefused("some text".into())
        );
        assert_eq!(
            explain("org.freedesktop.DBus.Error.NoReply"),
            SourceError::Bus("some text".into())
        );
    }
}
