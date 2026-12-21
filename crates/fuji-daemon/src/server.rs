use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fuji_core::{
    ByteLink, CardPhoto, DeviceInfo, Diagnostics, Fuji, FujiWake, ImportFormat, ImportSize,
    Importer, LiveProgress, LiveSession, PtpCamera, RecipeReader, RunControl, RunOptions,
    SessionLog, TcpLink, Transport, UsbLink, group_card_photos, group_local_files,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, Notify};

use crate::b2::{B2Archiver, DaemonSettings, FolioHandoff, PhotoIndex};
use crate::ble_linux::{BleCameraInfo, LinuxBluezGatt, scan_ble_cameras};
use crate::config::Config;
use crate::thumbs::{DecodedImage, ThumbStore};
use crate::usb_linux::{LinuxUsbCamera, UsbCameraInfo, list_usb_cameras};
use crate::wifi_linux::LinuxWifiManager;

#[derive(Debug, Deserialize)]
pub struct RpcRequest {
    pub id: serde_json::Value,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct RpcResponse {
    pub id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct StatusSnapshot {
    pub busy: bool,
    pub phase: String,
    pub connected: bool,
    pub battery: Option<f64>,
    pub usb_cameras: Vec<UsbCameraInfo>,
    pub ble_cameras: Vec<BleCameraInfo>,
    pub photos_dir: String,
    pub b2_remote: Option<String>,
    pub progress: Option<LiveProgress>,
    pub auto_sync: bool,
    pub import_format: String,
    pub b2_syncing: bool,
    pub b2_done: usize,
    pub b2_total: usize,
    pub b2_speed_mbps_x10: u64,
    pub b2_last_error: Option<String>,
}

struct DaemonState {
    busy: bool,
    preview_running: bool,
    phase: String,
    control: Option<Arc<RunControl>>,
    live_session: Option<LiveSession>,
    usb: Arc<LinuxUsbCamera>,
    last_progress: Option<LiveProgress>,
    last_card_photos: Vec<CardPhoto>,
    live_card_thumbs: HashMap<u32, DecodedImage>,
    last_report_stamp: Option<String>,
    b2_syncing: bool,
    b2_done: usize,
    b2_total: usize,
    b2_speed_mbps_x10: u64,
    b2_last_error: Option<String>,
}

#[derive(Clone)]
pub struct FujiDaemon {
    pub config: Config,
    state: Arc<Mutex<DaemonState>>,
    idle_notify: Arc<Notify>,
    sync_notify: Arc<Notify>,
}

impl FujiDaemon {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            state: Arc::new(Mutex::new(DaemonState {
                busy: false,
                preview_running: false,
                phase: "Idle".into(),
                control: None,
                live_session: None,
                usb: Arc::new(LinuxUsbCamera::new()),
                last_progress: None,
                last_card_photos: Vec::new(),
                live_card_thumbs: HashMap::new(),
                last_report_stamp: None,
                b2_syncing: false,
                b2_done: 0,
                b2_total: 0,
                b2_speed_mbps_x10: 0,
                b2_last_error: None,
            })),
            idle_notify: Arc::new(Notify::new()),
            sync_notify: Arc::new(Notify::new()),
        }
    }

    /// Spawn the daemon-owned background auto-sync worker with exponential backoff retry so
    /// imports finish uploading to Backblaze B2 and indexing into Folio even after the GUI closes.
    pub fn start_background_tasks(self: &Arc<Self>) {
        let daemon = self.clone();
        tokio::spawn(async move {
            let mut backoff_secs: u64 = 60;
            // Initial short settle delay after daemon startup
            tokio::time::sleep(Duration::from_secs(4)).await;
            loop {
                let settings = PhotoIndex::open(&daemon.config.cache_dir)
                    .map(|idx| idx.get_settings())
                    .unwrap_or_default();
                let has_remote = daemon
                    .config
                    .b2_remote
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if settings.auto_sync && has_remote {
                    let needs_work = PhotoIndex::open(&daemon.config.cache_dir)
                        .and_then(|idx| idx.scan_directory(&daemon.config.photos_dir))
                        .map(|files| files.iter().any(|p| !p.archived_b2))
                        .unwrap_or(false);
                    if needs_work {
                        match daemon.run_b2_archive_tracked(false, None).await {
                            Ok(_) => {
                                backoff_secs = 60;
                            }
                            Err(e) => {
                                tracing::warn!("background B2 auto-sync failed (retry in {backoff_secs}s): {e}");
                                backoff_secs = (backoff_secs * 2).min(600);
                            }
                        }
                    } else {
                        backoff_secs = 60;
                    }
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                    _ = daemon.sync_notify.notified() => {
                        backoff_secs = 60;
                    }
                }
            }
        });
    }

    pub async fn run_unix_server(self: Arc<Self>) -> std::io::Result<()> {
        if let Some(parent) = self.config.socket_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if self.config.socket_path.exists() {
            let _ = fs::remove_file(&self.config.socket_path);
        }
        let listener = UnixListener::bind(&self.config.socket_path)?;
        tracing::info!("fuji-bridged listening on {:?}", self.config.socket_path);
        loop {
            let (stream, _) = listener.accept().await?;
            let daemon = self.clone();
            tokio::spawn(async move {
                if let Err(e) = daemon.handle_client(stream).await {
                    tracing::warn!("client error: {e}");
                }
            });
        }
    }

    async fn handle_client(&self, stream: UnixStream) -> std::io::Result<()> {
        let (reader, mut writer) = stream.into_split();
        let mut lines = BufReader::new(reader).lines();
        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let resp = match serde_json::from_str::<RpcRequest>(&line) {
                Ok(req) => self.dispatch(req).await,
                Err(e) => RpcResponse {
                    id: serde_json::Value::Null,
                    result: None,
                    error: Some(format!("invalid JSON-RPC request: {e}")),
                },
            };
            let mut out = serde_json::to_string(&resp).unwrap_or_default();
            out.push('\n');
            writer.write_all(out.as_bytes()).await?;
        }
        Ok(())
    }

    pub async fn dispatch(&self, req: RpcRequest) -> RpcResponse {
        let res = match req.method.as_str() {
            "ping" => Ok(serde_json::json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") })),
            "status" => self.rpc_status().await,
            "library" => self.rpc_library(&req.params),
            "recipes" => self.rpc_recipes(),
            "browse" => self.rpc_transfer(req.params, true).await,
            "browse_start" => self.rpc_browse_start(req.params).await,
            "card_previews" => self.rpc_card_previews().await,
            "import" => self.rpc_transfer(req.params, false).await,
            "delete" => self.rpc_delete(req.params).await,
            "archive_b2" => self.rpc_archive_b2(req.params).await,
            "sync_folio" => self.rpc_sync_folio(),
            "get_settings" => self.rpc_get_settings(),
            "set_settings" => self.rpc_set_settings(req.params),
            "offload_rafs" => self.rpc_offload_rafs(req.params),
            "fetch_raf" => self.rpc_fetch_raf(req.params),
            "decode_thumb" => self.rpc_decode_thumb(req.params),
            "inspect" => self.rpc_inspect(req.params),
            "diagnostics" => self.rpc_diagnostics().await,
            "backups" => self.rpc_backups(),
            "stop" => self.rpc_stop().await,
            "disconnect" => self.rpc_disconnect().await,
            other => Err(format!("unknown method: {other}")),
        };
        match res {
            Ok(val) => RpcResponse {
                id: req.id,
                result: Some(val),
                error: None,
            },
            Err(err) => RpcResponse {
                id: req.id,
                result: None,
                error: Some(err),
            },
        }
    }

    async fn rpc_status(&self) -> Result<serde_json::Value, String> {
        let usb_cameras = list_usb_cameras();
        let ble_cameras = scan_ble_cameras(Duration::ZERO).await.unwrap_or_default();
        let settings = PhotoIndex::open(&self.config.cache_dir)
            .map(|idx| idx.get_settings())
            .unwrap_or_default();
        let st = self.state.lock().await;
        let snap = StatusSnapshot {
            busy: st.busy,
            phase: st.phase.clone(),
            connected: st.live_session.is_some() || !usb_cameras.is_empty(),
            battery: st.live_session.as_ref().and_then(LiveSession::battery),
            usb_cameras,
            ble_cameras,
            photos_dir: self.config.photos_dir.display().to_string(),
            b2_remote: self.config.b2_remote.clone(),
            progress: st.last_progress.clone(),
            auto_sync: settings.auto_sync,
            import_format: settings.import_format,
            b2_syncing: st.b2_syncing,
            b2_done: st.b2_done,
            b2_total: st.b2_total,
            b2_speed_mbps_x10: st.b2_speed_mbps_x10,
            b2_last_error: st.b2_last_error.clone(),
        };
        serde_json::to_value(snap).map_err(|e| e.to_string())
    }

    fn rpc_library(&self, params: &serde_json::Value) -> Result<serde_json::Value, String> {
        let limit = params
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(usize::MAX);
        let with_thumbs = params
            .get("with_thumbs")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let max_edge = params
            .get("max_edge")
            .and_then(|v| v.as_u64())
            .unwrap_or(320) as u32;

        let index = PhotoIndex::open(&self.config.cache_dir).map_err(|e| e.to_string())?;
        let indexed = index
            .scan_directory(&self.config.photos_dir)
            .map_err(|e| e.to_string())?;
        let paths: Vec<_> = indexed.iter().map(|i| i.path.clone()).collect();
        let mut pairs = group_local_files(&paths);
        // Sort newest-first by stem (DSCFxxxx descending)
        pairs.sort_by(|a, b| b.stem.cmp(&a.stem));
        let total_pairs = pairs.len();
        if pairs.len() > limit {
            pairs.truncate(limit);
        }

        let by_name: HashMap<&str, &crate::b2::IndexedPhoto> =
            indexed.iter().map(|i| (i.name.as_str(), i)).collect();
        let offloaded_rafs = index.list_offloaded_rafs().unwrap_or_default();
        let mut offloaded_by_stem: HashMap<String, &crate::b2::IndexedPhoto> = HashMap::new();
        for raf in &offloaded_rafs {
            if let Some(stem) = Path::new(&raf.name).file_stem().and_then(|s| s.to_str()) {
                offloaded_by_stem.insert(stem.to_ascii_uppercase(), raf);
            }
        }

        // Parallel thumbnail decoding on multi-core CPU (cached on disk -> instant on repeat).
        let mut thumbs: HashMap<String, DecodedImage> = HashMap::new();
        if with_thumbs {
            let store = ThumbStore::new(&self.config.cache_dir);
            let sources: Vec<(String, std::path::PathBuf)> = pairs
                .iter()
                .filter_map(|p| {
                    let src = p.jpeg_path.as_ref().or(p.raw_path.as_ref())?;
                    Some((p.stem.clone(), src.clone()))
                })
                .collect();
            let results: Vec<(String, Option<DecodedImage>)> = std::thread::scope(|s| {
                let workers = std::thread::available_parallelism()
                    .map(|n| n.get().min(8))
                    .unwrap_or(4);
                let chunk_size = (sources.len() / workers).max(1);
                let mut handles = Vec::new();
                for chunk in sources.chunks(chunk_size) {
                    let store_ref = &store;
                    handles.push(s.spawn(move || {
                        chunk
                            .iter()
                            .map(|(stem, path)| {
                                (stem.clone(), store_ref.decode_to_rgba(path, max_edge).ok())
                            })
                            .collect::<Vec<_>>()
                    }));
                }
                let mut all = Vec::with_capacity(sources.len());
                for h in handles {
                    if let Ok(mut part) = h.join() {
                        all.append(&mut part);
                    }
                }
                all
            });
            for (stem, dec) in results {
                if let Some(d) = dec {
                    thumbs.insert(stem, d);
                }
            }
        }

        let enriched_pairs: Vec<serde_json::Value> = pairs
            .iter()
            .map(|p| {
                let meta = p
                    .jpeg_name
                    .as_deref()
                    .and_then(|n| by_name.get(n))
                    .or_else(|| p.raw_name.as_deref().and_then(|n| by_name.get(n)));
                let thumb = thumbs.get(&p.stem);
                let size_bytes: u64 = p
                    .jpeg_name
                    .as_deref()
                    .and_then(|n| by_name.get(n))
                    .map(|m| m.size)
                    .unwrap_or(0)
                    + p.raw_name
                        .as_deref()
                        .and_then(|n| by_name.get(n))
                        .map(|m| m.size)
                        .unwrap_or(0);
                let offloaded_raf = if !p.has_raw() {
                    offloaded_by_stem.get(&p.stem.to_ascii_uppercase()).copied()
                } else {
                    None
                };
                serde_json::json!({
                    "stem": p.stem,
                    "has_jpeg": p.has_jpeg(),
                    "has_raw": p.has_raw(),
                    "raw_offloaded": offloaded_raf.is_some(),
                    "raw_b2_name": offloaded_raf.map(|r| r.name.clone()),
                    "jpeg_name": p.jpeg_name,
                    "raw_name": p.raw_name,
                    "jpeg_path": p.jpeg_path,
                    "raw_path": p.raw_path,
                    "size_bytes": size_bytes,
                    "archived_b2": meta.map(|m| m.archived_b2).unwrap_or(false),
                    "recipe_film": meta.and_then(|m| m.recipe_film.clone()),
                    "thumb": thumb,
                })
            })
            .collect();

        let archived_count = indexed.iter().filter(|i| i.archived_b2).count();
        let offloadable_raf_bytes: u64 = pairs
            .iter()
            .filter_map(|p| {
                if !p.has_jpeg() || !p.has_raw() {
                    return None;
                }
                let rname = p.raw_name.as_deref()?;
                let rmeta = by_name.get(rname)?;
                if rmeta.archived_b2 {
                    Some(rmeta.size)
                } else {
                    None
                }
            })
            .sum();
        serde_json::to_value(serde_json::json!({
            "photos_dir": self.config.photos_dir,
            "total_files": indexed.len(),
            "total_pairs": total_pairs,
            "archived_b2": archived_count,
            "offloaded_rafs": offloaded_rafs.len(),
            "offloadable_raf_bytes": offloadable_raf_bytes,
            "pairs": pairs,
            "items": enriched_pairs,
            "files": indexed,
        }))
        .map_err(|e| e.to_string())
    }

    fn rpc_recipes(&self) -> Result<serde_json::Value, String> {
        let index = PhotoIndex::open(&self.config.cache_dir).map_err(|e| e.to_string())?;
        let groups = index
            .recipe_groups(&self.config.photos_dir)
            .map_err(|e| e.to_string())?;
        let store = ThumbStore::new(&self.config.cache_dir);
        let items: Vec<_> = groups
            .into_iter()
            .map(|(recipe, count, sample)| {
                let sample_path = self.config.photos_dir.join(&sample);
                let thumb = store.decode_to_rgba(&sample_path, 240).ok();
                serde_json::json!({
                    "signature": recipe.signature(),
                    "recipe": recipe,
                    "count": count,
                    "sample": sample,
                    "thumb": thumb,
                })
            })
            .collect();
        Ok(serde_json::json!({ "groups": items }))
    }

    fn rpc_inspect(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let path_str = params
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or("missing path")?;
        let max_edge = params
            .get("max_edge")
            .and_then(|v| v.as_u64())
            .unwrap_or(1400) as u32;
        let path = Path::new(path_str);
        let store = ThumbStore::new(&self.config.cache_dir);
        let decoded = store.decode_to_rgba(path, max_edge)?;
        let (recipe, shot) = RecipeReader::read_file(path);
        let recipe_rows: Vec<(String, String)> = recipe
            .as_ref()
            .map(|r| {
                r.rows()
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let exif_rows: Vec<(String, String)> = shot
            .rows()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Ok(serde_json::json!({
            "image": decoded,
            "recipe_rows": recipe_rows,
            "exif_rows": exif_rows,
        }))
    }

    async fn rpc_diagnostics(&self) -> Result<serde_json::Value, String> {
        let mut lines = Vec::new();
        let usb = list_usb_cameras();
        lines.push(format!("Photos dir : {}", self.config.photos_dir.display()));
        lines.push(format!(
            "B2 remote  : {}",
            self.config.b2_remote.as_deref().unwrap_or("(disabled)")
        ));
        lines.push(format!("Socket     : {}", self.config.socket_path.display()));
        lines.push(format!("USB cameras: {}", usb.len()));
        for c in &usb {
            lines.push(format!(
                "USB OK     : {} (VID {:04x} PID {:04x}, bus {} addr {})",
                c.product, c.vendor_id, c.product_id, c.bus_id, c.address
            ));
        }
        match scan_ble_cameras(Duration::from_millis(800)).await {
            Ok(ble) => {
                lines.push(format!("BLE cameras: {}", ble.len()));
                for b in ble {
                    lines.push(format!(
                        "BLE        : {} [{}] paired={} connected={}",
                        b.name, b.address, b.paired, b.connected
                    ));
                }
            }
            Err(e) => lines.push(format!("BLE status : {e}")),
        }
        if let Ok(entries) = fs::read_dir(&self.config.diagnostics_dir) {
            let mut logs: Vec<String> = entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| n.ends_with(".txt") || n.ends_with(".json"))
                .collect();
            logs.sort();
            logs.reverse();
            lines.push(format!("Diagnostics reports: {}", logs.len()));
            for name in logs.into_iter().take(8) {
                lines.push(format!("  report   : {name}"));
            }
        }
        Ok(serde_json::json!({ "lines": lines }))
    }

    fn rpc_backups(&self) -> Result<serde_json::Value, String> {
        let mut items = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.config.backups_dir) {
            for e in entries.flatten() {
                let path = e.path();
                if path.is_file() {
                    let name = e.file_name().to_string_lossy().to_string();
                    let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                    items.push(serde_json::json!({
                        "name": name,
                        "size_bytes": size,
                        "path": path.display().to_string(),
                    }));
                }
            }
        }
        items.sort_by(|a, b| {
            b.get("name")
                .and_then(|v| v.as_str())
                .cmp(&a.get("name").and_then(|v| v.as_str()))
        });
        Ok(serde_json::json!({ "backups": items }))
    }

    async fn rpc_browse_start(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        {
            let st = self.state.lock().await;
            if st.busy && st.preview_running {
                return Ok(serde_json::json!({ "started": true, "already_running": true }));
            }
            if st.busy {
                return Err("a camera import is already in progress".into());
            }
        }
        let daemon = self.clone();
        tokio::spawn(async move {
            let _ = daemon.rpc_transfer(params, true).await;
        });
        Ok(serde_json::json!({ "started": true }))
    }

    async fn rpc_card_previews(&self) -> Result<serde_json::Value, String> {
        let st = self.state.lock().await;
        let pairs = group_card_photos(&st.last_card_photos);
        let done = st
            .last_progress
            .as_ref()
            .map(|p| p.index)
            .unwrap_or(pairs.len());
        let total = st
            .last_progress
            .as_ref()
            .map(|p| p.count)
            .unwrap_or(pairs.len());
        Ok(serde_json::json!({
            "busy": st.busy,
            "preview_running": st.preview_running,
            "phase": st.phase,
            "done": done,
            "total": total,
            "pairs": pairs,
            "thumbs": st.live_card_thumbs,
        }))
    }

    async fn rpc_transfer(
        &self,
        params: serde_json::Value,
        preview_only: bool,
    ) -> Result<serde_json::Value, String> {
        let raw_transport = params
            .get("transport")
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        let use_ble_wifi = raw_transport == "ble-wifi" || raw_transport == "ble_wifi";
        let transport = match raw_transport {
            "usb" => Transport::Usb,
            "wifi" | "ble-wifi" | "ble_wifi" => Transport::Wifi,
            _ => {
                if !list_usb_cameras().is_empty() {
                    Transport::Usb
                } else {
                    Transport::Wifi
                }
            }
        };
        let host = params
            .get("host")
            .and_then(|v| v.as_str())
            .unwrap_or(Fuji::CAMERA_HOST)
            .to_string();
        let port = params
            .get("port")
            .and_then(|v| v.as_u64())
            .unwrap_or(Fuji::PORT as u64) as u16;
        let latest = params
            .get("latest")
            .and_then(|v| v.as_u64())
            .filter(|&n| n > 0)
            .map(|n| n as usize);
        let format = match params.get("format").and_then(|v| v.as_str()) {
            Some("jpg_only") | Some("jpg") => ImportFormat::JpgOnly,
            Some("raw_only") | Some("raw") => ImportFormat::RawOnly,
            Some("jpg_and_raw") | Some("jpg-raw") => ImportFormat::JpgAndRaw,
            _ => {
                if transport == Transport::Usb {
                    self.config.default_usb_format
                } else {
                    self.config.default_wifi_format
                }
            }
        };
        let mut only: Option<HashSet<u32>> = params
            .get("only")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect())
            .filter(|s: &HashSet<u32>| !s.is_empty());

        // If a direct import is requested while a background preview scan is still running,
        // immediately preempt/cancel the preview scan and wait for the camera link to become idle.
        if !preview_only {
            let mut need_wait = false;
            {
                let mut st = self.state.lock().await;
                if st.busy && st.preview_running {
                    st.phase = "Switching to direct import...".into();
                    if let Some(ref ctrl) = st.control {
                        ctrl.abort();
                    }
                    need_wait = true;
                }
            }
            if need_wait {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
                loop {
                    let still_busy = {
                        let st = self.state.lock().await;
                        st.busy
                    };
                    if !still_busy {
                        break;
                    }
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let _ = tokio::time::timeout(
                        remaining.min(Duration::from_millis(250)),
                        self.idle_notify.notified(),
                    )
                    .await;
                }
            }
        }

        let control = RunControl::new(false);
        let (usb, reuse) = {
            let mut st = self.state.lock().await;
            if st.busy {
                return Err("a camera operation is already in progress".into());
            }
            // Expand selected `only` handles to include both JPG & RAW handles of each selected pair.
            if let Some(ref mut set) = only {
                let pairs = group_card_photos(&st.last_card_photos);
                let mut expanded = set.clone();
                for pair in pairs {
                    let hit_j = pair.jpeg_handle.is_some_and(|h| set.contains(&h));
                    let hit_r = pair.raw_handle.is_some_and(|h| set.contains(&h));
                    if hit_j || hit_r {
                        if let Some(jh) = pair.jpeg_handle {
                            expanded.insert(jh);
                        }
                        if let Some(rh) = pair.raw_handle {
                            expanded.insert(rh);
                        }
                    }
                }
                *set = expanded;
            }
            st.busy = true;
            st.preview_running = preview_only;
            if preview_only {
                st.last_card_photos.clear();
                st.live_card_thumbs.clear();
                st.last_progress = None;
            }
            st.phase = if use_ble_wifi {
                "Waking camera via BLE".into()
            } else if preview_only {
                "Streaming previews".into()
            } else {
                "Importing".into()
            };
            st.control = Some(control.clone());
            let reuse = if transport == Transport::Wifi && !use_ble_wifi {
                st.live_session.take()
            } else {
                None
            };
            (st.usb.clone(), reuse)
        };

        // Optional BLE wake -> NetworkManager Wi-Fi join
        let mut wifi_mgr: Option<LinuxWifiManager> = None;
        let mut ble_guard: Option<LinuxBluezGatt> = None;
        let mut bound_iface: Option<String> = None;
        if use_ble_wifi {
            let ble_res: Result<(), String> = async {
                let ble = scan_ble_cameras(Duration::from_secs(4))
                    .await
                    .map_err(|e| e.to_string())?;
                let cam = ble.first().ok_or("No Fujifilm camera advertising over BLE")?;
                let gatt = LinuxBluezGatt::connect(&cam.object_path, Duration::from_secs(15))
                    .await
                    .map_err(|e| e.to_string())?;
                let token = cam.advert.as_ref().and_then(|a| a.token.as_deref());
                let wifi = FujiWake::run(&gatt, token, |_, _| {})
                    .await
                    .map_err(|e| e.to_string())?;
                let mut mgr = LinuxWifiManager::new(self.config.wifi_interface.as_deref())
                    .await
                    .map_err(|e| e.to_string())?;
                let iface = mgr
                    .join_camera(&wifi.ssid, &wifi.password)
                    .await
                    .map_err(|e| e.to_string())?;
                bound_iface = Some(iface);
                wifi_mgr = Some(mgr);
                ble_guard = Some(gatt);
                Ok(())
            }
            .await;
            if let Err(e) = ble_res {
                let mut st = self.state.lock().await;
                st.busy = false;
                st.preview_running = false;
                st.phase = "Idle".into();
                st.control = None;
                drop(st);
                self.idle_notify.notify_waiters();
                return Err(e);
            }
        }

        let link: Arc<dyn ByteLink> = if let Some(ref live) = reuse {
            live.link.clone()
        } else if transport == Transport::Usb {
            Arc::new(UsbLink::new(usb, Duration::from_secs(20)))
        } else {
            let bind_iface = bound_iface.or_else(|| {
                if host == Fuji::CAMERA_HOST {
                    self.config.wifi_interface.clone()
                } else {
                    None
                }
            });
            Arc::new(
                TcpLink::new(&host, port)
                    .with_bind_interface(bind_iface)
                    .with_timeouts(Duration::from_secs(8), Duration::from_secs(10)),
            )
        };

        let label = match (transport, preview_only) {
            (Transport::Usb, true) => "usb-browse",
            (Transport::Usb, false) => "usb-import",
            (Transport::Wifi, true) => "wifi-browse",
            (Transport::Wifi, false) => "wifi-import",
        };
        let log = Arc::new(SessionLog::new(Some(&self.config.diagnostics_dir), label));
        let log_cb = log.clone();

        let previews = Arc::new(std::sync::Mutex::new(Vec::<CardPhoto>::new()));
        let preview_cb = if preview_only {
            let p = previews.clone();
            let state_live = self.state.clone();
            let cache_dir = self.config.cache_dir.clone();
            Some(Arc::new(move |photo: CardPhoto| {
                let decoded = if !photo.thumb.is_empty() {
                    ThumbStore::new(&cache_dir)
                        .decode_bytes_to_rgba(
                            &format!("card_{}_{}", photo.handle, photo.name),
                            &photo.thumb,
                            photo.orientation,
                            320,
                        )
                        .ok()
                } else {
                    None
                };
                p.lock().unwrap().push(photo.clone());
                if let Ok(mut st) = state_live.try_lock() {
                    if let Some(dec) = decoded {
                        st.live_card_thumbs.insert(photo.handle, dec);
                    }
                    st.last_card_photos.push(photo);
                }
            }) as fuji_core::session::PreviewCallback)
        } else {
            None
        };

        let state_prog = self.state.clone();
        let progress_cb = Arc::new(move |p: LiveProgress| {
            if let Ok(mut st) = state_prog.try_lock() {
                st.last_progress = Some(p);
            }
        });

        let opts = RunOptions {
            live: true,
            save_directory: if preview_only {
                None
            } else {
                Some(self.config.photos_dir.clone())
            },
            host: host.clone(),
            transport,
            latest,
            only,
            preview: preview_cb,
            progress: Some(progress_cb),
            transfer_timeout: Some(Duration::from_secs(30)),
            size: ImportSize::Original,
            format,
            keep_open: transport == Transport::Wifi && !use_ble_wifi,
            reuse,
            control,
            ..Default::default()
        };

        let (result, live) = Importer::session(link, opts, Arc::new(move |l| log_cb.append(l))).await;
        log.close();

        if let Some(g) = ble_guard {
            g.disconnect().await;
        }
        if let Some(mut mgr) = wifi_mgr {
            mgr.restore().await;
        }

        let report = Diagnostics::build(
            &log,
            if transport == Transport::Usb {
                "USB"
            } else {
                "Wi-Fi"
            },
            &host,
            DeviceInfo::current("NixOS", "fuji-bridged"),
            result.clone(),
        );
        let _ = Diagnostics::save(&self.config.diagnostics_dir, &report);

        let collected = previews.lock().unwrap().clone();
        let mut card_thumbs: HashMap<u32, DecodedImage> = HashMap::new();
        if preview_only {
            let store = ThumbStore::new(&self.config.cache_dir);
            for p in &collected {
                if !p.thumb.is_empty()
                    && let Ok(dec) = store.decode_bytes_to_rgba(
                        &format!("card_{}_{}", p.handle, p.name),
                        &p.thumb,
                        p.orientation,
                        320,
                    )
                {
                    card_thumbs.insert(p.handle, dec);
                }
            }
        }
        let pairs = if preview_only {
            Some(group_card_photos(&collected))
        } else {
            None
        };

        {
            let mut st = self.state.lock().await;
            st.busy = false;
            st.preview_running = false;
            st.phase = if result.ok { "Done".into() } else { "Stopped".into() };
            st.control = None;
            st.live_session = live;
            st.last_report_stamp = Some(report.stamp.clone());
            if preview_only {
                st.last_card_photos = collected;
                for (h, dec) in &card_thumbs {
                    st.live_card_thumbs.insert(*h, dec.clone());
                }
            }
        }
        self.idle_notify.notify_waiters();
        if !preview_only && result.ok {
            self.sync_notify.notify_one();
        }

        serde_json::to_value(serde_json::json!({
            "result": result,
            "report_stamp": report.stamp,
            "average_mbps": report.average_mbps,
            "pairs": pairs,
            "thumbs": card_thumbs,
        }))
        .map_err(|e| e.to_string())
    }

    async fn rpc_delete(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let handles: HashSet<u32> = params
            .get("handles")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect())
            .unwrap_or_default();
        if handles.is_empty() {
            return Err("no handles specified".into());
        }
        let host = params
            .get("host")
            .and_then(|v| v.as_str())
            .unwrap_or(Fuji::CAMERA_HOST)
            .to_string();
        let port = params
            .get("port")
            .and_then(|v| v.as_u64())
            .unwrap_or(Fuji::PORT as u64) as u16;
        let transport = match params.get("transport").and_then(|v| v.as_str()) {
            Some("usb") => Transport::Usb,
            _ => Transport::Wifi,
        };

        let (usb, reuse) = {
            let mut st = self.state.lock().await;
            (st.usb.clone(), st.live_session.take())
        };
        let link: Arc<dyn ByteLink> = if let Some(ref live) = reuse {
            live.link.clone()
        } else if transport == Transport::Usb {
            Arc::new(UsbLink::new(usb, Duration::from_secs(20)))
        } else {
            Arc::new(TcpLink::new(&host, port))
        };

        let (res, live) = Importer::session(
            link,
            RunOptions {
                live: true,
                host,
                transport,
                only: Some(handles),
                delete: true,
                keep_open: transport == Transport::Wifi,
                reuse,
                ..Default::default()
            },
            Arc::new(|_| {}),
        )
        .await;
        self.state.lock().await.live_session = live;
        serde_json::to_value(res).map_err(|e| e.to_string())
    }

    async fn run_b2_archive_tracked(
        &self,
        dry_run: bool,
        remote_override: Option<String>,
    ) -> Result<crate::b2::ArchiveSummary, String> {
        {
            let mut st = self.state.lock().await;
            if st.b2_syncing && !dry_run {
                return Err("B2 sync already in progress".into());
            }
            if !dry_run {
                st.b2_syncing = true;
                st.b2_done = 0;
                st.b2_total = 0;
                st.b2_speed_mbps_x10 = 0;
                st.b2_last_error = None;
            }
        }
        let photos_dir = self.config.photos_dir.clone();
        let cache_dir = self.config.cache_dir.clone();
        let remote = remote_override.or_else(|| self.config.b2_remote.clone());
        let state_arc = self.state.clone();
        let res = tokio::task::spawn_blocking(move || {
            let summary = B2Archiver::archive_with_progress(
                &photos_dir,
                &cache_dir,
                remote.as_deref(),
                dry_run,
                |done, total, bps| {
                    if !dry_run
                        && let Ok(mut st) = state_arc.try_lock()
                    {
                        st.b2_done = done;
                        st.b2_total = total;
                        st.b2_speed_mbps_x10 = ((bps / 1_048_576.0) * 10.0).round() as u64;
                    }
                },
            )
            .map_err(|e| e.to_string())?;
            if !dry_run {
                let _ = FolioHandoff::reconcile_b2(&photos_dir, &cache_dir, remote.as_deref());
            }
            Ok::<_, String>(summary)
        })
        .await
        .map_err(|e| format!("B2 worker join error: {e}"))?;

        if !dry_run {
            let mut st = self.state.lock().await;
            st.b2_syncing = false;
            match &res {
                Ok(_) => st.b2_last_error = None,
                Err(e) => st.b2_last_error = Some(e.clone()),
            }
        }
        res
    }

    async fn rpc_archive_b2(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let dry_run = params
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let remote = params
            .get("remote")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let summary = self.run_b2_archive_tracked(dry_run, remote).await?;
        serde_json::to_value(summary).map_err(|e| e.to_string())
    }

    fn rpc_sync_folio(&self) -> Result<serde_json::Value, String> {
        let summary = FolioHandoff::reconcile_b2(
            &self.config.photos_dir,
            &self.config.cache_dir,
            self.config.b2_remote.as_deref(),
        );
        serde_json::to_value(summary).map_err(|e| e.to_string())
    }

    fn rpc_get_settings(&self) -> Result<serde_json::Value, String> {
        let index = PhotoIndex::open(&self.config.cache_dir).map_err(|e| e.to_string())?;
        let s: DaemonSettings = index.get_settings();
        serde_json::to_value(s).map_err(|e| e.to_string())
    }

    fn rpc_set_settings(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let auto_sync = params.get("auto_sync").and_then(|v| v.as_bool());
        let import_format = params.get("import_format").and_then(|v| v.as_str());
        let index = PhotoIndex::open(&self.config.cache_dir).map_err(|e| e.to_string())?;
        let s = index
            .set_settings(auto_sync, import_format)
            .map_err(|e| e.to_string())?;
        if s.auto_sync {
            self.sync_notify.notify_one();
        }
        serde_json::to_value(s).map_err(|e| e.to_string())
    }

    fn rpc_offload_rafs(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let dry_run = params
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let remote = params
            .get("remote")
            .and_then(|v| v.as_str())
            .or(self.config.b2_remote.as_deref());
        let stems: Option<Vec<String>> = params
            .get("stems")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                    .collect()
            });
        let summary = B2Archiver::offload_verified_rafs(
            &self.config.photos_dir,
            &self.config.cache_dir,
            remote,
            dry_run,
            stems.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        serde_json::to_value(summary).map_err(|e| e.to_string())
    }

    fn rpc_fetch_raf(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let filename = params
            .get("filename")
            .and_then(|v| v.as_str())
            .ok_or("missing filename")?;
        let remote = params
            .get("remote")
            .and_then(|v| v.as_str())
            .or(self.config.b2_remote.as_deref());
        let summary = B2Archiver::fetch_offloaded_raf(
            &self.config.photos_dir,
            &self.config.cache_dir,
            remote,
            filename,
        )
        .map_err(|e| e.to_string())?;
        serde_json::to_value(summary).map_err(|e| e.to_string())
    }

    fn rpc_decode_thumb(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let path_str = params
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or("missing path")?;
        let max_edge = params
            .get("max_edge")
            .and_then(|v| v.as_u64())
            .unwrap_or(512) as u32;
        let store = ThumbStore::new(&self.config.cache_dir);
        let decoded = store.decode_to_rgba(Path::new(path_str), max_edge)?;
        serde_json::to_value(decoded).map_err(|e| e.to_string())
    }

    async fn rpc_stop(&self) -> Result<serde_json::Value, String> {
        let st = self.state.lock().await;
        if let Some(c) = &st.control {
            c.abort();
        }
        Ok(serde_json::json!({ "stopped": true }))
    }

    async fn rpc_disconnect(&self) -> Result<serde_json::Value, String> {
        let mut st = self.state.lock().await;
        if let Some(live) = st.live_session.take() {
            live.link.close().await;
        }
        st.usb.close_session().await;
        st.phase = "Disconnected".into();
        Ok(serde_json::json!({ "disconnected": true }))
    }
}
