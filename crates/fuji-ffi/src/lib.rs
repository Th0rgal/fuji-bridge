use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use fuji_core::ble::FujiBackup;
use fuji_core::{
    ByteLink, CameraWifi, CardPhoto, Fuji, FujiAdvert, FujiWake, GattClient, GattError,
    ImportFormat, ImportSize, Importer, LinkError, PtpCamera, RecipeReader, RunControl, RunOptions,
    TcpLink, Transport, UsbLink, group_card_photos,
};
use uuid::Uuid;

uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("{detail}")]
    Failed { detail: String },
}

#[derive(uniffi::Object)]
pub struct FfiCancelToken {
    inner: Arc<RunControl>,
}

#[uniffi::export]
impl FfiCancelToken {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: RunControl::new(false),
        })
    }

    pub fn cancel(&self) {
        self.inner.abort();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.is_aborted()
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiCameraWifi {
    pub ssid: String,
    pub password: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiAdvert {
    pub kind: String,
    pub tag: String,
    pub token: Option<Vec<u8>>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiRecipe {
    pub film: String,
    pub text: String,
    pub rows_json: String,
    pub shot_json: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiRunResult {
    pub ok: bool,
    pub reason: String,
    pub summary: String,
    pub copied_count: u32,
    pub already_count: u32,
    pub pairs_json: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiBackupResult {
    pub name: String,
    pub data: Vec<u8>,
}

/// Kotlin-implemented Android USB OTG bridge (`UsbManager` + `bulkTransfer`).
#[uniffi::export(with_foreign)]
pub trait AndroidUsbBridge: Send + Sync {
    fn open_session(&self) -> Result<(), FfiError>;
    /// Send a PTP command container + optional data payload; returns `data_payload || 4-byte len || response`.
    fn send_ptp(&self, command: Vec<u8>, out_data: Option<Vec<u8>>) -> Result<Vec<u8>, FfiError>;
    fn close_session(&self);
}

/// Kotlin-implemented Android BLE GATT bridge (`BluetoothGatt` serialized queue + CCCD notify/indicate).
#[uniffi::export(with_foreign)]
pub trait AndroidGattBridge: Send + Sync {
    fn has_characteristic(&self, uuid: String) -> bool;
    fn read_characteristic(&self, uuid: String) -> Result<Vec<u8>, FfiError>;
    fn write_characteristic(&self, uuid: String, value: Vec<u8>) -> Result<(), FfiError>;
    fn subscribe_characteristic(&self, uuid: String, is_indication: bool);
    fn next_value(&self, uuid: String, timeout_ms: u64) -> Option<Vec<u8>>;
}

/// Kotlin-implemented progress & event listener for Compose UI state updates.
#[uniffi::export(with_foreign)]
pub trait AndroidProgressListener: Send + Sync {
    fn on_progress(&self, index: u32, count: u32, name: String, got: u64, total: u64, mbps: f64);
    fn on_log(&self, title: String, detail: String);
}

struct UsbBridgeAdapter(Arc<dyn AndroidUsbBridge>);

#[async_trait]
impl PtpCamera for UsbBridgeAdapter {
    async fn open_session(&self, _timeout: Duration) -> Result<(), LinkError> {
        let bridge = self.0.clone();
        tokio::task::spawn_blocking(move || bridge.open_session())
            .await
            .map_err(|e| LinkError::Io(e.to_string()))?
            .map_err(|e| LinkError::Io(e.to_string()))
    }

    async fn send(&self, command: &[u8], out: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>), LinkError> {
        let bridge = self.0.clone();
        let cmd = command.to_vec();
        let out_vec = out.map(|b| b.to_vec());
        let packed = tokio::task::spawn_blocking(move || bridge.send_ptp(cmd, out_vec))
            .await
            .map_err(|e| LinkError::Io(e.to_string()))?
            .map_err(|e| LinkError::Io(e.to_string()))?;
        if packed.len() < 4 {
            return Err(LinkError::ShortRead);
        }
        let data_len = u32::from_le_bytes([packed[0], packed[1], packed[2], packed[3]]) as usize;
        if 4 + data_len > packed.len() {
            return Err(LinkError::ShortRead);
        }
        Ok((
            packed[4..4 + data_len].to_vec(),
            packed[4 + data_len..].to_vec(),
        ))
    }

    async fn close_session(&self) {
        let bridge = self.0.clone();
        let _ = tokio::task::spawn_blocking(move || bridge.close_session()).await;
    }
}

struct GattBridgeAdapter(Arc<dyn AndroidGattBridge>);

#[async_trait]
impl GattClient for GattBridgeAdapter {
    async fn has(&self, c: Uuid) -> bool {
        let b = self.0.clone();
        let u = c.to_string();
        tokio::task::spawn_blocking(move || b.has_characteristic(u))
            .await
            .unwrap_or(false)
    }

    async fn read(&self, c: Uuid) -> Result<Vec<u8>, GattError> {
        let b = self.0.clone();
        let u = c.to_string();
        tokio::task::spawn_blocking(move || b.read_characteristic(u))
            .await
            .map_err(|e| GattError::Other(e.to_string()))?
            .map_err(|e| {
                let s = e.to_string();
                if s.contains("PAIRING_PENDING") || s.contains("INSUFFICIENT_ENCRYPTION") {
                    GattError::PairingPending
                } else {
                    GattError::Other(s)
                }
            })
    }

    async fn write(&self, c: Uuid, value: &[u8]) -> Result<(), GattError> {
        let b = self.0.clone();
        let u = c.to_string();
        let v = value.to_vec();
        tokio::task::spawn_blocking(move || b.write_characteristic(u, v))
            .await
            .map_err(|e| GattError::Other(e.to_string()))?
            .map_err(|e| GattError::Other(e.to_string()))
    }

    async fn subscribe(&self, c: Uuid, indication: bool) {
        let b = self.0.clone();
        let u = c.to_string();
        let _ = tokio::task::spawn_blocking(move || b.subscribe_characteristic(u, indication)).await;
    }

    async fn next_value(&self, c: Uuid, timeout: Duration) -> Option<Vec<u8>> {
        let b = self.0.clone();
        let u = c.to_string();
        let ms = timeout.as_millis() as u64;
        tokio::task::spawn_blocking(move || b.next_value(u, ms))
            .await
            .ok()
            .flatten()
    }
}

#[uniffi::export]
pub fn parse_ble_advert(manufacturer_payload: Vec<u8>, service_uuids: Vec<String>) -> Option<FfiAdvert> {
    let uuids: Vec<Uuid> = service_uuids
        .iter()
        .filter_map(|s| Uuid::parse_str(s).ok())
        .collect();
    let adv = FujiAdvert::parse_payload(&manufacturer_payload, &uuids)?;
    Some(FfiAdvert {
        kind: format!("{:?}", adv.kind).to_lowercase(),
        tag: adv.tag,
        token: adv.token,
    })
}

#[uniffi::export]
pub fn read_recipe_from_file(path: String) -> Option<FfiRecipe> {
    let (recipe, shot) = RecipeReader::read_file(&PathBuf::from(path));
    let r = recipe?;
    Some(FfiRecipe {
        film: r.film.clone(),
        text: r.text(),
        rows_json: serde_json::to_string(&r.rows()).unwrap_or_else(|_| "[]".into()),
        shot_json: serde_json::to_string(&shot.rows()).unwrap_or_else(|_| "[]".into()),
    })
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn ble_wake_wifi(
    gatt: Arc<dyn AndroidGattBridge>,
    token: Option<Vec<u8>>,
    listener: Option<Arc<dyn AndroidProgressListener>>,
) -> Result<FfiCameraWifi, FfiError> {
    let adapter = GattBridgeAdapter(gatt);
    let wifi: CameraWifi = FujiWake::run(&adapter, token.as_deref(), |t, d| {
        if let Some(ref l) = listener {
            l.on_log(t.into(), d.into());
        }
    })
    .await
    .map_err(|e| FfiError::Failed {
        detail: e.to_string(),
    })?;
    Ok(FfiCameraWifi {
        ssid: wifi.ssid,
        password: wifi.password,
    })
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn ble_download_backup(
    gatt: Arc<dyn AndroidGattBridge>,
    listener: Option<Arc<dyn AndroidProgressListener>>,
) -> Result<FfiBackupResult, FfiError> {
    let adapter = GattBridgeAdapter(gatt);
    let (name, data) = FujiBackup::run(
        &adapter,
        |got, _| {
            if let Some(ref l) = listener {
                l.on_progress(0, 1, "backup.dat".into(), got as u64, 0, 0.0);
            }
        },
        |t, d| {
            if let Some(ref l) = listener {
                l.on_log(t.into(), d.into());
            }
        },
    )
    .await
    .map_err(|e| FfiError::Failed {
        detail: e.to_string(),
    })?;
    Ok(FfiBackupResult { name, data })
}

#[allow(clippy::too_many_arguments)]
#[uniffi::export(async_runtime = "tokio")]
pub async fn import_over_wifi(
    host: String,
    port: u16,
    save_dir: String,
    latest: Option<u32>,
    format: String,
    size: String,
    only_handles: Option<Vec<u32>>,
    cancel: Option<Arc<FfiCancelToken>>,
    listener: Option<Arc<dyn AndroidProgressListener>>,
) -> FfiRunResult {
    let link: Arc<dyn ByteLink> = Arc::new(
        TcpLink::new(&host, port).with_timeouts(Duration::from_secs(8), Duration::from_secs(10)),
    );
    run_import_impl(
        link,
        Transport::Wifi,
        host,
        Some(PathBuf::from(save_dir)),
        latest.map(|n| n as usize),
        parse_format(&format),
        parse_size(&size),
        only_handles,
        false,
        cancel,
        listener,
    )
    .await
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn import_over_usb(
    usb: Arc<dyn AndroidUsbBridge>,
    save_dir: String,
    latest: Option<u32>,
    format: String,
    only_handles: Option<Vec<u32>>,
    cancel: Option<Arc<FfiCancelToken>>,
    listener: Option<Arc<dyn AndroidProgressListener>>,
) -> FfiRunResult {
    let link: Arc<dyn ByteLink> = Arc::new(UsbLink::new(
        Arc::new(UsbBridgeAdapter(usb)),
        Duration::from_secs(20),
    ));
    run_import_impl(
        link,
        Transport::Usb,
        "usb".into(),
        Some(PathBuf::from(save_dir)),
        latest.map(|n| n as usize),
        parse_format(&format),
        ImportSize::Original,
        only_handles,
        false,
        cancel,
        listener,
    )
    .await
}

#[uniffi::export(async_runtime = "tokio")]
pub async fn browse_over_wifi(
    host: String,
    port: u16,
    latest: Option<u32>,
    cancel: Option<Arc<FfiCancelToken>>,
    listener: Option<Arc<dyn AndroidProgressListener>>,
) -> FfiRunResult {
    let link: Arc<dyn ByteLink> = Arc::new(
        TcpLink::new(&host, port).with_timeouts(Duration::from_secs(8), Duration::from_secs(10)),
    );
    run_import_impl(
        link,
        Transport::Wifi,
        host,
        None,
        latest.map(|n| n as usize),
        ImportFormat::JpgAndRaw,
        ImportSize::Original,
        None,
        true,
        cancel,
        listener,
    )
    .await
}

fn parse_format(s: &str) -> ImportFormat {
    match s {
        "jpg_only" => ImportFormat::JpgOnly,
        "raw_only" => ImportFormat::RawOnly,
        _ => ImportFormat::JpgAndRaw,
    }
}

fn parse_size(s: &str) -> ImportSize {
    match s {
        "small" => ImportSize::Small,
        "extra_small" => ImportSize::ExtraSmall,
        _ => ImportSize::Original,
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_import_impl(
    link: Arc<dyn ByteLink>,
    transport: Transport,
    host: String,
    save_directory: Option<PathBuf>,
    latest: Option<usize>,
    format: ImportFormat,
    size: ImportSize,
    only_handles: Option<Vec<u32>>,
    preview_only: bool,
    cancel: Option<Arc<FfiCancelToken>>,
    listener: Option<Arc<dyn AndroidProgressListener>>,
) -> FfiRunResult {
    let previews = Arc::new(std::sync::Mutex::new(Vec::<CardPhoto>::new()));
    let preview_cb = if preview_only {
        let p = previews.clone();
        Some(Arc::new(move |photo: CardPhoto| {
            p.lock().unwrap().push(photo);
        }) as fuji_core::session::PreviewCallback)
    } else {
        None
    };

    let progress_cb = listener.clone().map(|l| {
        Arc::new(move |p: fuji_core::LiveProgress| {
            l.on_progress(
                p.index as u32,
                p.count as u32,
                p.name,
                p.got as u64,
                p.total as u64,
                p.bytes_per_second / 1_048_576.0,
            );
        }) as fuji_core::session::ProgressCallback
    });

    let log_cb = Arc::new(move |line: fuji_core::TraceLine| {
        if let Some(ref l) = listener {
            l.on_log(line.title, line.detail);
        }
    });

    let res = Importer::run(
        link,
        RunOptions {
            live: true,
            save_directory,
            host,
            transport,
            latest,
            only: only_handles.map(|v| v.into_iter().collect::<HashSet<_>>()),
            preview: preview_cb,
            progress: progress_cb,
            transfer_timeout: Some(Duration::from_secs(30)),
            size,
            format,
            control: cancel
                .map(|c| c.inner.clone())
                .unwrap_or_else(|| RunControl::new(false)),
            ..Default::default()
        },
        log_cb,
    )
    .await;

    let copied_count = res.files.iter().filter(|f| f.state == "full").count() as u32;
    let already_count = res.files.iter().filter(|f| f.state == "already").count() as u32;
    let pairs_json = if preview_only {
        serde_json::to_string(&group_card_photos(&previews.lock().unwrap()))
            .unwrap_or_else(|_| "[]".into())
    } else {
        "[]".into()
    };

    FfiRunResult {
        ok: res.ok,
        reason: res.reason,
        summary: res.summary,
        copied_count,
        already_count,
        pairs_json,
    }
}

#[uniffi::export]
pub fn fuji_default_host() -> String {
    Fuji::CAMERA_HOST.into()
}

#[uniffi::export]
pub fn fuji_default_port() -> u16 {
    Fuji::PORT
}
