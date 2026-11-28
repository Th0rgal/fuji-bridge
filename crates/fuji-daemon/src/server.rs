use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fuji_core::{
    ByteLink, CardPhoto, DeviceInfo, Diagnostics, Fuji, ImportFormat, ImportSize, Importer,
    LiveProgress, LiveSession, PtpCamera, RunControl, RunOptions, SessionLog, TcpLink, Transport,
    UsbLink, group_card_photos, group_local_files,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex;

use crate::b2::{B2Archiver, PhotoIndex};
use crate::ble_linux::{BleCameraInfo, scan_ble_cameras};
use crate::config::Config;
use crate::thumbs::ThumbStore;
use crate::usb_linux::{UsbCameraInfo, LinuxUsbCamera, list_usb_cameras};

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
}

struct DaemonState {
    busy: bool,
    phase: String,
    control: Option<Arc<RunControl>>,
    live_session: Option<LiveSession>,
    usb: Arc<LinuxUsbCamera>,
    last_progress: Option<LiveProgress>,
    last_card_photos: Vec<CardPhoto>,
    last_report_stamp: Option<String>,
}

pub struct FujiDaemon {
    pub config: Config,
    state: Arc<Mutex<DaemonState>>,
}

impl FujiDaemon {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            state: Arc::new(Mutex::new(DaemonState {
                busy: false,
                phase: "Idle".into(),
                control: None,
                live_session: None,
                usb: Arc::new(LinuxUsbCamera::new()),
                last_progress: None,
                last_card_photos: Vec::new(),
                last_report_stamp: None,
            })),
        }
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
            "library" => self.rpc_library(),
            "recipes" => self.rpc_recipes(),
            "browse" => self.rpc_transfer(req.params, true).await,
            "import" => self.rpc_transfer(req.params, false).await,
            "delete" => self.rpc_delete(req.params).await,
            "archive_b2" => self.rpc_archive_b2(req.params),
            "decode_thumb" => self.rpc_decode_thumb(req.params),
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
        };
        serde_json::to_value(snap).map_err(|e| e.to_string())
    }

    fn rpc_library(&self) -> Result<serde_json::Value, String> {
        let index = PhotoIndex::open(&self.config.cache_dir).map_err(|e| e.to_string())?;
        let indexed = index
            .scan_directory(&self.config.photos_dir)
            .map_err(|e| e.to_string())?;
        let paths: Vec<_> = indexed.iter().map(|i| i.path.clone()).collect();
        let pairs = group_local_files(&paths);
        let archived_count = indexed.iter().filter(|i| i.archived_b2).count();
        serde_json::to_value(serde_json::json!({
            "photos_dir": self.config.photos_dir,
            "total_files": indexed.len(),
            "archived_b2": archived_count,
            "pairs": pairs,
            "files": indexed,
        }))
        .map_err(|e| e.to_string())
    }

    fn rpc_recipes(&self) -> Result<serde_json::Value, String> {
        let index = PhotoIndex::open(&self.config.cache_dir).map_err(|e| e.to_string())?;
        let groups = index
            .recipe_groups(&self.config.photos_dir)
            .map_err(|e| e.to_string())?;
        let items: Vec<_> = groups
            .into_iter()
            .map(|(recipe, count, sample)| {
                serde_json::json!({
                    "signature": recipe.signature(),
                    "recipe": recipe,
                    "count": count,
                    "sample": sample,
                })
            })
            .collect();
        Ok(serde_json::json!({ "groups": items }))
    }

    async fn rpc_transfer(
        &self,
        params: serde_json::Value,
        preview_only: bool,
    ) -> Result<serde_json::Value, String> {
        let transport = match params.get("transport").and_then(|v| v.as_str()) {
            Some("usb") => Transport::Usb,
            Some("wifi") => Transport::Wifi,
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
            .map(|n| n as usize);
        let format = match params.get("format").and_then(|v| v.as_str()) {
            Some("jpg_only") => ImportFormat::JpgOnly,
            Some("raw_only") => ImportFormat::RawOnly,
            Some("jpg_and_raw") => ImportFormat::JpgAndRaw,
            _ => {
                if transport == Transport::Usb {
                    self.config.default_usb_format
                } else {
                    self.config.default_wifi_format
                }
            }
        };
        let only: Option<HashSet<u32>> = params
            .get("only")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect());

        let control = RunControl::new(false);
        let (usb, reuse) = {
            let mut st = self.state.lock().await;
            if st.busy {
                return Err("a camera operation is already in progress".into());
            }
            st.busy = true;
            st.phase = if preview_only {
                "Reading the card".into()
            } else {
                "Importing".into()
            };
            st.control = Some(control.clone());
            let reuse = if transport == Transport::Wifi {
                st.live_session.take()
            } else {
                None
            };
            (st.usb.clone(), reuse)
        };

        let link: Arc<dyn ByteLink> = if let Some(ref live) = reuse {
            live.link.clone()
        } else if transport == Transport::Usb {
            Arc::new(UsbLink::new(usb, Duration::from_secs(20)))
        } else {
            let bind_iface = if host == Fuji::CAMERA_HOST {
                self.config.wifi_interface.clone()
            } else {
                None
            };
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
            Some(Arc::new(move |photo: CardPhoto| {
                p.lock().unwrap().push(photo);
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
            keep_open: transport == Transport::Wifi,
            reuse,
            control,
            ..Default::default()
        };

        let (result, live) = Importer::session(link, opts, Arc::new(move |l| log_cb.append(l))).await;
        log.close();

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
        let pairs = if preview_only {
            Some(group_card_photos(&collected))
        } else {
            None
        };

        {
            let mut st = self.state.lock().await;
            st.busy = false;
            st.phase = if result.ok { "Done".into() } else { "Stopped".into() };
            st.control = None;
            st.live_session = live;
            st.last_report_stamp = Some(report.stamp.clone());
            if preview_only {
                st.last_card_photos = collected;
            }
        }

        serde_json::to_value(serde_json::json!({
            "result": result,
            "report_stamp": report.stamp,
            "average_mbps": report.average_mbps,
            "pairs": pairs,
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

    fn rpc_archive_b2(&self, params: serde_json::Value) -> Result<serde_json::Value, String> {
        let dry_run = params
            .get("dry_run")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let remote = params
            .get("remote")
            .and_then(|v| v.as_str())
            .or(self.config.b2_remote.as_deref());
        let summary = B2Archiver::archive(
            &self.config.photos_dir,
            &self.config.cache_dir,
            remote,
            dry_run,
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
