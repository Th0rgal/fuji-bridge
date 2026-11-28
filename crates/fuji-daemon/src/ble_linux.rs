use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use fuji_core::{BleError, FujiAdvert, FujiBle, GattClient, GattError};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use uuid::Uuid;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BleCameraInfo {
    pub object_path: String,
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub advert: Option<FujiAdvert>,
}

/// Discover nearby or already-bonded Fujifilm cameras via BlueZ D-Bus (`org.bluez`).
pub async fn scan_ble_cameras(scan_duration: Duration) -> Result<Vec<BleCameraInfo>, BleError> {
    let conn = Connection::system()
        .await
        .map_err(|e| BleError::Gatt(GattError::Other(format!("D-Bus system bus: {e}"))))?;

    let adapter = find_adapter(&conn).await?;
    let adapter_proxy = Proxy::new(&conn, "org.bluez", adapter.as_str(), "org.bluez.Adapter1")
        .await
        .map_err(|e| BleError::Gatt(GattError::Other(e.to_string())))?;

    let powered: bool = adapter_proxy
        .get_property("Powered")
        .await
        .unwrap_or(false);
    if !powered {
        return Err(BleError::Off);
    }

    if !scan_duration.is_zero() {
        let _ = adapter_proxy.call::<_, _, ()>("StartDiscovery", &()).await;
        tokio::time::sleep(scan_duration).await;
        let _ = adapter_proxy.call::<_, _, ()>("StopDiscovery", &()).await;
    }

    let objects = managed_objects(&conn).await?;
    let mut cameras = Vec::new();
    for (path, ifaces) in objects {
        let Some(dev) = ifaces.get("org.bluez.Device1") else {
            continue;
        };
        let uuids: Vec<Uuid> = dev
            .get("UUIDs")
            .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| Uuid::parse_str(&s).ok())
            .collect();

        let advert = extract_fuji_advert(dev, &uuids);
        let has_fuji_service = uuids
            .iter()
            .any(|u| FujiBle::ADVERTISED_SERVICES.contains(u) || *u == FujiBle::CONFIG_SERVICE);
        if advert.is_none() && !has_fuji_service {
            continue;
        }
        let address = dev
            .get("Address")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let name = dev
            .get("Alias")
            .or_else(|| dev.get("Name"))
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_else(|| "Fujifilm".into());
        let paired = dev
            .get("Paired")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(false);
        let connected = dev
            .get("Connected")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(false);
        cameras.push(BleCameraInfo {
            object_path: path.to_string(),
            address,
            name,
            paired,
            connected,
            advert,
        });
    }
    Ok(cameras)
}

/// BlueZ D-Bus GATT client implementing `fuji_core::GattClient`.
pub struct LinuxBluezGatt {
    conn: Connection,
    device_path: String,
    chars: HashMap<Uuid, String>,
    rx: Mutex<HashMap<Uuid, mpsc::UnboundedReceiver<Vec<u8>>>>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl LinuxBluezGatt {
    pub async fn connect(device_path: &str, timeout: Duration) -> Result<Self, BleError> {
        let conn = Connection::system()
            .await
            .map_err(|e| BleError::Gatt(GattError::Other(e.to_string())))?;
        let dev = Proxy::new(&conn, "org.bluez", device_path, "org.bluez.Device1")
            .await
            .map_err(|e| BleError::Gatt(GattError::Other(e.to_string())))?;

        let connected: bool = dev.get_property("Connected").await.unwrap_or(false);
        if !connected {
            tokio::time::timeout(timeout, dev.call::<_, _, ()>("Connect", &()))
                .await
                .map_err(|_| BleError::Timeout("connecting over Bluetooth".into()))?
                .map_err(|e| BleError::Disconnected(e.to_string()))?;
        }

        // Wait up to `timeout` for ServicesResolved == true.
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let resolved: bool = dev.get_property("ServicesResolved").await.unwrap_or(false);
            if resolved {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(BleError::Timeout("discovering GATT services".into()));
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }

        let objects = managed_objects(&conn).await?;
        let prefix = format!("{device_path}/");
        let mut chars = HashMap::new();
        for (path, ifaces) in objects {
            let path_str = path.to_string();
            if !path_str.starts_with(&prefix) {
                continue;
            }
            if let Some(ch) = ifaces.get("org.bluez.GattCharacteristic1")
                && let Some(uuid_str) = ch
                    .get("UUID")
                    .and_then(|v| String::try_from(v.clone()).ok())
                && let Ok(uuid) = Uuid::parse_str(&uuid_str)
            {
                chars.insert(uuid, path_str);
            }
        }

        Ok(Self {
            conn,
            device_path: device_path.to_string(),
            chars,
            rx: Mutex::new(HashMap::new()),
            tasks: Mutex::new(Vec::new()),
        })
    }

    pub async fn disconnect(&self) {
        for h in self.tasks.lock().unwrap().drain(..) {
            h.abort();
        }
        if let Ok(dev) = Proxy::new(
            &self.conn,
            "org.bluez",
            self.device_path.as_str(),
            "org.bluez.Device1",
        )
        .await
        {
            let _ = dev.call::<_, _, ()>("Disconnect", &()).await;
        }
    }

    fn map_err(err: zbus::Error) -> GattError {
        let msg = err.to_string();
        if msg.contains("NotPermitted")
            || msg.contains("NotAuthorized")
            || msg.contains("Authentication")
            || msg.contains("Encryption")
        {
            GattError::PairingPending
        } else if msg.contains("NotConnected") || msg.contains("Disconnected") {
            GattError::Disconnected(msg)
        } else {
            GattError::Other(msg)
        }
    }
}

#[async_trait]
impl GattClient for LinuxBluezGatt {
    async fn has(&self, characteristic: Uuid) -> bool {
        self.chars.contains_key(&characteristic)
    }

    async fn read(&self, characteristic: Uuid) -> Result<Vec<u8>, GattError> {
        let path = self
            .chars
            .get(&characteristic)
            .ok_or(GattError::Missing(characteristic))?;
        let proxy = Proxy::new(
            &self.conn,
            "org.bluez",
            path.as_str(),
            "org.bluez.GattCharacteristic1",
        )
        .await
        .map_err(Self::map_err)?;
        let opts: HashMap<&str, Value<'_>> = HashMap::new();
        proxy
            .call::<_, _, Vec<u8>>("ReadValue", &(opts,))
            .await
            .map_err(Self::map_err)
    }

    async fn write(&self, characteristic: Uuid, value: &[u8]) -> Result<(), GattError> {
        let path = self
            .chars
            .get(&characteristic)
            .ok_or(GattError::Missing(characteristic))?;
        let proxy = Proxy::new(
            &self.conn,
            "org.bluez",
            path.as_str(),
            "org.bluez.GattCharacteristic1",
        )
        .await
        .map_err(Self::map_err)?;
        let opts: HashMap<&str, Value<'_>> = HashMap::new();
        proxy
            .call::<_, _, ()>("WriteValue", &(value.to_vec(), opts))
            .await
            .map_err(Self::map_err)
    }

    async fn subscribe(&self, characteristic: Uuid, _indication: bool) {
        let Some(path) = self.chars.get(&characteristic).cloned() else {
            return;
        };
        let Ok(proxy) = Proxy::new(
            &self.conn,
            "org.bluez",
            path.as_str(),
            "org.bluez.GattCharacteristic1",
        )
        .await
        else {
            return;
        };
        let (tx, rx) = mpsc::unbounded_channel();
        self.rx.lock().unwrap().insert(characteristic, rx);
        let conn = self.conn.clone();
        let watch_path = path.clone();
        let handle = tokio::spawn(async move {
            if let Ok(p) = Proxy::new(
                &conn,
                "org.bluez",
                watch_path.as_str(),
                "org.bluez.GattCharacteristic1",
            )
            .await
            {
                let mut stream = p.receive_property_changed::<Vec<u8>>("Value").await;
                while let Some(change) = stream.next().await {
                    if let Ok(val) = change.get().await {
                        let _ = tx.send(val);
                    }
                }
            }
        });
        self.tasks.lock().unwrap().push(handle);
        let _ = proxy.call::<_, _, ()>("StartNotify", &()).await;
    }

    async fn next_value(&self, characteristic: Uuid, timeout: Duration) -> Option<Vec<u8>> {
        let mut rx = self.rx.lock().unwrap().remove(&characteristic)?;
        let result = if timeout.is_zero() {
            rx.try_recv().ok()
        } else {
            tokio::time::timeout(timeout, rx.recv()).await.ok().flatten()
        };
        self.rx.lock().unwrap().insert(characteristic, rx);
        result
    }
}

async fn managed_objects(conn: &Connection) -> Result<ManagedObjects, BleError> {
    let proxy = Proxy::new(
        conn,
        "org.bluez",
        "/",
        "org.freedesktop.DBus.ObjectManager",
    )
    .await
    .map_err(|e| BleError::Gatt(GattError::Other(e.to_string())))?;
    proxy
        .call::<_, _, ManagedObjects>("GetManagedObjects", &())
        .await
        .map_err(|e| BleError::Gatt(GattError::Other(e.to_string())))
}

async fn find_adapter(conn: &Connection) -> Result<String, BleError> {
    let objects = managed_objects(conn).await?;
    objects
        .into_iter()
        .find(|(_, ifaces)| ifaces.contains_key("org.bluez.Adapter1"))
        .map(|(path, _)| path.to_string())
        .ok_or(BleError::Off)
}

fn extract_fuji_advert(dev: &HashMap<String, OwnedValue>, uuids: &[Uuid]) -> Option<FujiAdvert> {
    let mfg = dev.get("ManufacturerData")?;
    let map = HashMap::<u16, OwnedValue>::try_from(mfg.clone()).ok()?;
    let payload_val = map.get(&FujiBle::COMPANY_ID)?;
    let payload = Vec::<u8>::try_from(payload_val.clone()).ok()?;
    FujiAdvert::parse_payload(&payload, uuids)
}
