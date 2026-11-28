use std::collections::HashMap;
use std::time::Duration;

use thiserror::Error;
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::{Connection, Proxy};

#[derive(Debug, Error)]
pub enum WifiError {
    #[error("NetworkManager D-Bus unavailable: {0}")]
    Dbus(String),
    #[error("No Wi-Fi device found in NetworkManager")]
    NoWifiDevice,
    #[error("Failed to join {ssid}: {reason}")]
    JoinFailed { ssid: String, reason: String },
}

/// Manages temporary Wi-Fi association to `FUJIFILM-xxxx` through NetworkManager D-Bus
/// (`org.freedesktop.NetworkManager`), saving the previous Wi-Fi profile so we can restore
/// internet connectivity cleanly on disconnect.
pub struct LinuxWifiManager {
    conn: Connection,
    device_path: OwnedObjectPath,
    iface_name: String,
    previous_connection: Option<OwnedObjectPath>,
    temp_connection: Option<OwnedObjectPath>,
}

impl LinuxWifiManager {
    pub async fn new(preferred_iface: Option<&str>) -> Result<Self, WifiError> {
        let conn = Connection::system()
            .await
            .map_err(|e| WifiError::Dbus(e.to_string()))?;
        let nm = Proxy::new(
            &conn,
            "org.freedesktop.NetworkManager",
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.NetworkManager",
        )
        .await
        .map_err(|e| WifiError::Dbus(e.to_string()))?;

        let devices: Vec<OwnedObjectPath> = nm
            .call("GetDevices", &())
            .await
            .map_err(|e| WifiError::Dbus(e.to_string()))?;

        let mut chosen = None;
        for dev_path in devices {
            let dev = Proxy::new(
                &conn,
                "org.freedesktop.NetworkManager",
                dev_path.as_str(),
                "org.freedesktop.NetworkManager.Device",
            )
            .await
            .map_err(|e| WifiError::Dbus(e.to_string()))?;
            let dev_type: u32 = dev.get_property("DeviceType").await.unwrap_or(0);
            if dev_type != 2 {
                // NM_DEVICE_TYPE_WIFI == 2
                continue;
            }
            let iface: String = dev.get_property("Interface").await.unwrap_or_default();
            if let Some(pref) = preferred_iface
                && iface != pref
            {
                continue;
            }
            chosen = Some((dev_path, iface));
            break;
        }
        let (device_path, iface_name) = chosen.ok_or(WifiError::NoWifiDevice)?;
        Ok(Self {
            conn,
            device_path,
            iface_name,
            previous_connection: None,
            temp_connection: None,
        })
    }

    pub fn interface(&self) -> &str {
        &self.iface_name
    }

    /// Join the camera AP (`FUJIFILM-xxxx`) with WPA-PSK (or open if password is empty) and wait
    /// until the interface is activated.
    pub async fn join_camera(&mut self, ssid: &str, password: &str) -> Result<String, WifiError> {
        let dev = Proxy::new(
            &self.conn,
            "org.freedesktop.NetworkManager",
            self.device_path.as_str(),
            "org.freedesktop.NetworkManager.Device",
        )
        .await
        .map_err(|e| WifiError::Dbus(e.to_string()))?;

        if let Ok(active) = dev.get_property::<OwnedObjectPath>("ActiveConnection").await
            && active.as_str() != "/"
        {
            let ac = Proxy::new(
                &self.conn,
                "org.freedesktop.NetworkManager",
                active.as_str(),
                "org.freedesktop.NetworkManager.Connection.Active",
            )
            .await
            .ok();
            if let Some(ac) = ac
                && let Ok(conn_path) = ac.get_property::<OwnedObjectPath>("Connection").await
                && conn_path.as_str() != "/"
            {
                self.previous_connection = Some(conn_path);
            }
        }

        let mut settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::new();
        let mut conn_sec: HashMap<&str, Value<'_>> = HashMap::new();
        conn_sec.insert("type", Value::from("802-11-wireless"));
        conn_sec.insert("id", Value::from(format!("fuji-bridge-{ssid}")));
        conn_sec.insert("autoconnect", Value::from(false));
        settings.insert("connection", conn_sec);

        let mut wifi_sec: HashMap<&str, Value<'_>> = HashMap::new();
        wifi_sec.insert("ssid", Value::from(ssid.as_bytes().to_vec()));
        wifi_sec.insert("mode", Value::from("infrastructure"));
        wifi_sec.insert("hidden", Value::from(true));
        settings.insert("802-11-wireless", wifi_sec);

        if !password.is_empty() {
            let mut sec: HashMap<&str, Value<'_>> = HashMap::new();
            sec.insert("key-mgmt", Value::from("wpa-psk"));
            sec.insert("psk", Value::from(password));
            settings.insert("802-11-wireless-security", sec);
        }

        let mut ipv4: HashMap<&str, Value<'_>> = HashMap::new();
        ipv4.insert("method", Value::from("auto"));
        ipv4.insert("never-default", Value::from(true));
        settings.insert("ipv4", ipv4);

        let nm = Proxy::new(
            &self.conn,
            "org.freedesktop.NetworkManager",
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.NetworkManager",
        )
        .await
        .map_err(|e| WifiError::Dbus(e.to_string()))?;

        let root = OwnedObjectPath::try_from("/").unwrap();
        let (conn_path, _active_path): (OwnedObjectPath, OwnedObjectPath) = nm
            .call(
                "AddAndActivateConnection",
                &(settings, &self.device_path, &root),
            )
            .await
            .map_err(|e| WifiError::JoinFailed {
                ssid: ssid.into(),
                reason: e.to_string(),
            })?;
        self.temp_connection = Some(conn_path);

        // Wait up to 20s for NM_DEVICE_STATE_ACTIVATED (100).
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let state: u32 = dev.get_property("State").await.unwrap_or(0);
            if state == 100 {
                return Ok(self.iface_name.clone());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(WifiError::JoinFailed {
                    ssid: ssid.into(),
                    reason: format!("timed out waiting for Wi-Fi activation (state {state})"),
                });
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Delete the temporary camera profile and reconnect the previous Wi-Fi network.
    pub async fn restore(&mut self) {
        if let Some(temp) = self.temp_connection.take()
            && let Ok(p) = Proxy::new(
                &self.conn,
                "org.freedesktop.NetworkManager",
                temp.as_str(),
                "org.freedesktop.NetworkManager.Settings.Connection",
            )
            .await
        {
            let _ = p.call::<_, _, ()>("Delete", &()).await;
        }
        if let Some(prev) = self.previous_connection.take()
            && let Ok(nm) = Proxy::new(
                &self.conn,
                "org.freedesktop.NetworkManager",
                "/org/freedesktop/NetworkManager",
                "org.freedesktop.NetworkManager",
            )
            .await
        {
            let root = OwnedObjectPath::try_from("/").unwrap();
            let _ = nm
                .call::<_, _, OwnedObjectPath>("ActivateConnection", &(&prev, &self.device_path, &root))
                .await;
        }
    }
}
