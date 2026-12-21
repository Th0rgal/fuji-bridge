use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use fuji_core::ble::FujiBackup;
use fuji_core::{
    ByteFormat, ByteLink, CardPhoto, Catalog, DeviceInfo, Diagnostics, Fuji, FujiWake,
    ImportFormat, ImportSize, Importer, RunOptions, SessionLog, TcpLink, Transport, UsbLink,
    group_card_photos,
};
use fuji_daemon::Config;
use fuji_daemon::b2::{B2Archiver, FolioHandoff, PhotoIndex};
use fuji_daemon::ble_linux::{LinuxBluezGatt, scan_ble_cameras};
use fuji_daemon::server::{FujiDaemon, RpcRequest};
use fuji_daemon::usb_linux::{LinuxUsbCamera, list_usb_cameras};
use fuji_daemon::wifi_linux::LinuxWifiManager;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Copy, Clone, ValueEnum)]
enum CliTransport {
    Auto,
    Usb,
    Wifi,
    BleWifi,
}

#[derive(Copy, Clone, ValueEnum)]
enum CliFormat {
    Jpg,
    JpgRaw,
    Raw,
}

impl From<CliFormat> for ImportFormat {
    fn from(value: CliFormat) -> Self {
        match value {
            CliFormat::Jpg => ImportFormat::JpgOnly,
            CliFormat::JpgRaw => ImportFormat::JpgAndRaw,
            CliFormat::Raw => ImportFormat::RawOnly,
        }
    }
}

#[derive(Parser)]
#[command(name = "fuji-bridge-cli", about = "Fuji Bridge v2 CLI for NixOS/Linux")]
struct Cli {
    #[arg(long, global = true, default_value = Fuji::CAMERA_HOST)]
    host: String,
    #[arg(long, global = true, default_value_t = Fuji::PORT)]
    port: u16,
    #[arg(long, global = true)]
    photos_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum UiCmd {
    Status,
    Library {
        #[arg(long, default_value_t = 5000)]
        limit: usize,
    },
    Recipes,
    Browse {
        #[arg(long, default_value = "auto")]
        transport: String,
        #[arg(long)]
        latest: Option<usize>,
    },
    BrowseStart {
        #[arg(long, default_value = "auto")]
        transport: String,
        #[arg(long)]
        latest: Option<usize>,
    },
    CardPreviews,
    Import {
        #[arg(long, default_value = "auto")]
        transport: String,
        #[arg(long, default_value = "jpg-raw")]
        format: String,
        #[arg(long)]
        latest: Option<usize>,
        #[arg(long)]
        only: Option<String>,
    },
    Inspect {
        #[arg(long)]
        path: String,
        #[arg(long, default_value_t = 1400)]
        max_edge: u32,
    },
    Diagnostics,
    Backups,
    SetSettings {
        #[arg(long)]
        auto_sync: Option<bool>,
        #[arg(long)]
        import_format: Option<String>,
    },
    Stop,
}

#[derive(Subcommand)]
enum Cmd {
    /// Compact TSV bridge for the pure Lean 4 `FujiDesktop` GUI (speaks to `fuji-bridged`).
    Ui {
        #[command(subcommand)]
        action: UiCmd,
    },
    /// Inspect USB/BLE camera presence, NetworkManager Wi-Fi, and local library stats.
    Doctor,
    /// List photos on the camera card without copying them.
    Browse {
        #[arg(long, value_enum, default_value_t = CliTransport::Auto)]
        transport: CliTransport,
        #[arg(long)]
        latest: Option<usize>,
    },
    /// Import photos from the camera over USB, Wi-Fi, or BLE-woken Wi-Fi.
    Import {
        #[arg(long, value_enum, default_value_t = CliTransport::Auto)]
        transport: CliTransport,
        #[arg(long)]
        latest: Option<usize>,
        #[arg(long, value_enum)]
        format: Option<CliFormat>,
        #[arg(long)]
        resized_small: bool,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Benchmark GetPartialObject window sizes (256 KB .. 4 MB) without saving files.
    SpeedTest {
        #[arg(long, value_enum, default_value_t = CliTransport::Wifi)]
        transport: CliTransport,
    },
    /// Group imported photos by Fujifilm MakerNote recipe.
    Recipes,
    /// Download the camera's settings backup over Bluetooth LE.
    Backup {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Archive imported photos incrementally to Backblaze B2 with SHA256SUMS manifest.
    ArchiveB2 {
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Safely free local .RAF files verified in Backblaze B2 (matching SHA-256), keeping JPEGs & thumbnails.
    OffloadRafs {
        #[arg(long)]
        remote: Option<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        only: Option<String>,
    },
    /// Re-fetch an offloaded .RAF file from Backblaze B2 back into ~/Pictures/fuji.
    FetchRaf {
        filename: String,
        #[arg(long)]
        remote: Option<String>,
    },
    /// Trigger local Folio Photos import_dir + sync_now for ~/Pictures/fuji.
    SyncFolio,
    /// Replay XApp vs Fuji Bridge fault-injection comparison against VirtualBody.
    Compare,
}

fn sanitize(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

async fn call_daemon_or_local(
    cfg: &Config,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, String> {
    if let Ok(mut stream) = UnixStream::connect(&cfg.socket_path).await {
        let mut req = serde_json::to_string(&serde_json::json!({
            "id": 1,
            "method": method,
            "params": params,
        }))
        .map_err(|e| e.to_string())?;
        req.push('\n');
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(stream)
            .read_line(&mut line)
            .await
            .map_err(|e| e.to_string())?;
        let v: serde_json::Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
            return Err(err.to_string());
        }
        return v
            .get("result")
            .cloned()
            .ok_or_else(|| "empty RPC result".to_string());
    }

    // Direct in-process fallback when `fuji-bridged` isn't running yet.
    let daemon = FujiDaemon::new(cfg.clone());
    let resp = daemon
        .dispatch(RpcRequest {
            id: serde_json::json!(1),
            method: method.to_string(),
            params,
        })
        .await;
    if let Some(err) = resp.error {
        Err(err)
    } else {
        resp.result.ok_or_else(|| "empty local result".to_string())
    }
}

async fn handle_ui(action: UiCmd, cfg: &Config) -> Result<(), Box<dyn std::error::Error>> {
    match action {
        UiCmd::Status => {
            let v = call_daemon_or_local(cfg, "status", serde_json::json!({})).await?;
            let busy = v.get("busy").and_then(|x| x.as_bool()).unwrap_or(false);
            let phase = v.get("phase").and_then(|x| x.as_str()).unwrap_or("Idle");
            let conn = v.get("connected").and_then(|x| x.as_bool()).unwrap_or(false);
            let batt = v
                .get("battery")
                .and_then(|x| x.as_f64())
                .map(|b| format!("{}", (b * 100.0).round() as u64))
                .unwrap_or_default();
            let usb_name = v
                .get("usb_cameras")
                .and_then(|x| x.as_array())
                .and_then(|a| a.first())
                .and_then(|c| c.get("product"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            let ble_first = v
                .get("ble_cameras")
                .and_then(|x| x.as_array())
                .and_then(|a| a.first());
            let ble_name = ble_first
                .and_then(|c| c.get("name"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            let ble_addr = ble_first
                .and_then(|c| c.get("address"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            let photos_dir = v.get("photos_dir").and_then(|x| x.as_str()).unwrap_or("");
            let b2_remote = v.get("b2_remote").and_then(|x| x.as_str()).unwrap_or("");
            let speed_x10 = v
                .get("progress")
                .and_then(|p| p.get("bytes_per_second"))
                .and_then(|x| x.as_f64())
                .map(|bps| ((bps / 1_048_576.0) * 10.0).round() as u64)
                .unwrap_or(0);
            let done_cnt = v
                .get("progress")
                .and_then(|p| p.get("index"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let total_cnt = v
                .get("progress")
                .and_then(|p| p.get("count"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let auto_sync = v.get("auto_sync").and_then(|x| x.as_bool()).unwrap_or(true);
            let import_format = v.get("import_format").and_then(|x| x.as_str()).unwrap_or("jpg-raw");
            let b2_syncing = v.get("b2_syncing").and_then(|x| x.as_bool()).unwrap_or(false);
            let b2_done = v.get("b2_done").and_then(|x| x.as_u64()).unwrap_or(0);
            let b2_total = v.get("b2_total").and_then(|x| x.as_u64()).unwrap_or(0);
            let b2_speed_x10 = v.get("b2_speed_mbps_x10").and_then(|x| x.as_u64()).unwrap_or(0);
            let b2_err = v.get("b2_last_error").and_then(|x| x.as_str()).unwrap_or("");
            println!("busy\t{}", if busy { 1 } else { 0 });
            println!("phase\t{}", sanitize(phase));
            println!("connected\t{}", if conn { 1 } else { 0 });
            println!("battery\t{batt}");
            println!("usb_name\t{}", sanitize(usb_name));
            println!("ble_name\t{}", sanitize(ble_name));
            println!("ble_addr\t{}", sanitize(ble_addr));
            println!("photos_dir\t{}", sanitize(photos_dir));
            println!("b2_remote\t{}", sanitize(b2_remote));
            println!("speed_mbps_x10\t{speed_x10}");
            println!("done_count\t{done_cnt}");
            println!("total_count\t{total_cnt}");
            println!("auto_sync\t{}", if auto_sync { 1 } else { 0 });
            println!("import_format\t{}", sanitize(import_format));
            println!("b2_syncing\t{}", if b2_syncing { 1 } else { 0 });
            println!("b2_done\t{b2_done}");
            println!("b2_total\t{b2_total}");
            println!("b2_speed_mbps_x10\t{b2_speed_x10}");
            println!("b2_last_error\t{}", sanitize(b2_err));
        }
        UiCmd::Library { limit } => {
            let v = call_daemon_or_local(
                cfg,
                "library",
                serde_json::json!({ "limit": limit, "with_thumbs": true, "max_edge": 320 }),
            )
            .await?;
            println!(
                "META\tphotos_dir\t{}",
                sanitize(v.get("photos_dir").and_then(|x| x.as_str()).unwrap_or(""))
            );
            println!(
                "META\ttotal_files\t{}",
                v.get("total_files").and_then(|x| x.as_u64()).unwrap_or(0)
            );
            println!(
                "META\tarchived_b2\t{}",
                v.get("archived_b2").and_then(|x| x.as_u64()).unwrap_or(0)
            );
            println!(
                "META\toffloaded_rafs\t{}",
                v.get("offloaded_rafs").and_then(|x| x.as_u64()).unwrap_or(0)
            );
            println!(
                "META\toffloadable_raf_bytes\t{}",
                v.get("offloadable_raf_bytes").and_then(|x| x.as_u64()).unwrap_or(0)
            );
            if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
                for (idx, it) in items.iter().enumerate() {
                    let stem = it.get("stem").and_then(|x| x.as_str()).unwrap_or("");
                    let has_jpg = it.get("has_jpeg").and_then(|x| x.as_bool()).unwrap_or(false);
                    let has_raw = it.get("has_raw").and_then(|x| x.as_bool()).unwrap_or(false);
                    let raw_offloaded = it.get("raw_offloaded").and_then(|x| x.as_bool()).unwrap_or(false);
                    let raw_b2_name = it.get("raw_b2_name").and_then(|x| x.as_str()).unwrap_or("");
                    let arch = it.get("archived_b2").and_then(|x| x.as_bool()).unwrap_or(false);
                    let film = it.get("recipe_film").and_then(|x| x.as_str()).unwrap_or("");
                    let sz = it.get("size_bytes").and_then(|x| x.as_u64()).unwrap_or(0);
                    let fpath = it
                        .get("jpeg_path")
                        .and_then(|x| x.as_str())
                        .or_else(|| it.get("raw_path").and_then(|x| x.as_str()))
                        .unwrap_or("");
                    let rpath = it.get("raw_path").and_then(|x| x.as_str()).unwrap_or("");
                    let thumb = it.get("thumb");
                    let tpath = thumb
                        .and_then(|t| t.get("rgba_path"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let tw = thumb.and_then(|t| t.get("width")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let th = thumb.and_then(|t| t.get("height")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let w = if tw > 0 { tw } else { 6000 };
                    let h = if th > 0 { th } else { 4000 };
                    println!(
                        "TILE\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t\t{}\t{}\t{}\t{}\t{}\t0\t{}\t{}",
                        idx + 1,
                        sanitize(stem),
                        w,
                        h,
                        if has_jpg { 1 } else { 0 },
                        if has_raw { 1 } else { 0 },
                        if arch { 1 } else { 0 },
                        sanitize(film),
                        sz,
                        sanitize(fpath),
                        sanitize(rpath),
                        sanitize(tpath),
                        tw,
                        th,
                        if raw_offloaded { 1 } else { 0 },
                        sanitize(raw_b2_name)
                    );
                }
            }
        }
        UiCmd::Recipes => {
            let v = call_daemon_or_local(cfg, "recipes", serde_json::json!({})).await?;
            if let Some(groups) = v.get("groups").and_then(|x| x.as_array()) {
                for g in groups {
                    let film = g
                        .get("recipe")
                        .and_then(|r| r.get("film"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("Unknown");
                    let cnt = g.get("count").and_then(|x| x.as_u64()).unwrap_or(0);
                    let sample = g.get("sample").and_then(|x| x.as_str()).unwrap_or("");
                    let sig = g.get("signature").and_then(|x| x.as_str()).unwrap_or("");
                    let thumb = g.get("thumb");
                    let tpath = thumb
                        .and_then(|t| t.get("rgba_path"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let tw = thumb.and_then(|t| t.get("width")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let th = thumb.and_then(|t| t.get("height")).and_then(|x| x.as_u64()).unwrap_or(0);
                    println!(
                        "RECIPE\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        sanitize(film),
                        cnt,
                        sanitize(sample),
                        sanitize(sig),
                        sanitize(tpath),
                        tw,
                        th
                    );
                }
            }
        }
        UiCmd::Browse { transport, latest } => {
            let v = call_daemon_or_local(
                cfg,
                "browse",
                serde_json::json!({ "transport": transport, "latest": latest }),
            )
            .await?;
            let ok = v
                .get("result")
                .and_then(|r| r.get("ok"))
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let summary = v
                .get("result")
                .and_then(|r| r.get("summary"))
                .and_then(|x| x.as_str())
                .unwrap_or("Browse complete");
            if !ok {
                return Err(summary.into());
            }
            println!("SUMMARY\t{}", sanitize(summary));
            let thumbs = v.get("thumbs").and_then(|x| x.as_object());
            if let Some(pairs) = v.get("pairs").and_then(|x| x.as_array()) {
                for (idx, p) in pairs.iter().enumerate() {
                    let stem = p.get("stem").and_then(|x| x.as_str()).unwrap_or("");
                    let jh = p.get("jpeg_handle").and_then(|x| x.as_u64());
                    let rh = p.get("raw_handle").and_then(|x| x.as_u64());
                    let has_jpg = jh.is_some();
                    let has_raw = rh.is_some();
                    let handle = jh.or(rh).unwrap_or(0);
                    let sz = p.get("jpeg_bytes").and_then(|x| x.as_u64()).unwrap_or(0)
                        + p.get("raw_bytes").and_then(|x| x.as_u64()).unwrap_or(0);
                    let cap = p.get("captured").and_then(|x| x.as_str()).unwrap_or("");
                    let thumb = thumbs.and_then(|m| {
                        jh.and_then(|h| m.get(&h.to_string()))
                            .or_else(|| rh.and_then(|h| m.get(&h.to_string())))
                    });
                    let tpath = thumb
                        .and_then(|t| t.get("rgba_path"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let tw = thumb.and_then(|t| t.get("width")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let th = thumb.and_then(|t| t.get("height")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let w = if tw > 0 { tw } else { 6000 };
                    let h = if th > 0 { th } else { 4000 };
                    println!(
                        "TILE\t{}\t{}\t{}\t{}\t{}\t{}\t0\t\t{}\t{}\t\t\t{}\t{}\t{}\t{}",
                        idx + 1,
                        sanitize(stem),
                        w,
                        h,
                        if has_jpg { 1 } else { 0 },
                        if has_raw { 1 } else { 0 },
                        sz,
                        sanitize(cap),
                        sanitize(tpath),
                        tw,
                        th,
                        handle
                    );
                }
            }
        }
        UiCmd::BrowseStart { transport, latest } => {
            let v = call_daemon_or_local(
                cfg,
                "browse_start",
                serde_json::json!({ "transport": transport, "latest": latest }),
            )
            .await?;
            let started = v.get("started").and_then(|x| x.as_bool()).unwrap_or(false);
            if started {
                println!("STARTED");
            } else {
                return Err("failed to start preview scan".into());
            }
        }
        UiCmd::CardPreviews => {
            let v = call_daemon_or_local(cfg, "card_previews", serde_json::json!({})).await?;
            let running = v
                .get("preview_running")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let busy = v.get("busy").and_then(|x| x.as_bool()).unwrap_or(false);
            let done = v.get("done").and_then(|x| x.as_u64()).unwrap_or(0);
            let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(0);
            let phase = v.get("phase").and_then(|x| x.as_str()).unwrap_or("Idle");
            println!("META\tpreview_running\t{}", if running { 1 } else { 0 });
            println!("META\tbusy\t{}", if busy { 1 } else { 0 });
            println!("META\tdone\t{done}");
            println!("META\ttotal\t{total}");
            println!("META\tphase\t{}", sanitize(phase));
            let thumbs = v.get("thumbs").and_then(|x| x.as_object());
            if let Some(pairs) = v.get("pairs").and_then(|x| x.as_array()) {
                for (idx, p) in pairs.iter().enumerate() {
                    let stem = p.get("stem").and_then(|x| x.as_str()).unwrap_or("");
                    let jh = p.get("jpeg_handle").and_then(|x| x.as_u64());
                    let rh = p.get("raw_handle").and_then(|x| x.as_u64());
                    let has_jpg = jh.is_some();
                    let has_raw = rh.is_some();
                    let handle = jh.or(rh).unwrap_or(0);
                    let sz = p.get("jpeg_bytes").and_then(|x| x.as_u64()).unwrap_or(0)
                        + p.get("raw_bytes").and_then(|x| x.as_u64()).unwrap_or(0);
                    let cap = p.get("captured").and_then(|x| x.as_str()).unwrap_or("");
                    let thumb = thumbs.and_then(|m| {
                        jh.and_then(|h| m.get(&h.to_string()))
                            .or_else(|| rh.and_then(|h| m.get(&h.to_string())))
                    });
                    let tpath = thumb
                        .and_then(|t| t.get("rgba_path"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let tw = thumb.and_then(|t| t.get("width")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let th = thumb.and_then(|t| t.get("height")).and_then(|x| x.as_u64()).unwrap_or(0);
                    let w = if tw > 0 { tw } else { 6000 };
                    let h = if th > 0 { th } else { 4000 };
                    println!(
                        "TILE\t{}\t{}\t{}\t{}\t{}\t{}\t0\t\t{}\t{}\t\t\t{}\t{}\t{}\t{}",
                        idx + 1,
                        sanitize(stem),
                        w,
                        h,
                        if has_jpg { 1 } else { 0 },
                        if has_raw { 1 } else { 0 },
                        sz,
                        sanitize(cap),
                        sanitize(tpath),
                        tw,
                        th,
                        handle
                    );
                }
            }
        }
        UiCmd::Import {
            transport,
            format,
            latest,
            only,
        } => {
            let only_vec: Option<Vec<u32>> = only.map(|raw| {
                raw.split(',')
                    .filter_map(|s| s.trim().parse::<u32>().ok())
                    .collect()
            });
            let v = call_daemon_or_local(
                cfg,
                "import",
                serde_json::json!({
                    "transport": transport,
                    "format": format,
                    "latest": latest,
                    "only": only_vec,
                }),
            )
            .await?;
            let ok = v
                .get("result")
                .and_then(|r| r.get("ok"))
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let summary = v
                .get("result")
                .and_then(|r| r.get("summary"))
                .and_then(|x| x.as_str())
                .unwrap_or("Import complete");
            if !ok {
                return Err(summary.into());
            }
            println!("{summary}");
        }
        UiCmd::Inspect { path, max_edge } => {
            let v = call_daemon_or_local(
                cfg,
                "inspect",
                serde_json::json!({ "path": path, "max_edge": max_edge }),
            )
            .await?;
            if let Some(im) = v.get("image") {
                println!(
                    "IMAGE\t{}\t{}\t{}",
                    sanitize(im.get("rgba_path").and_then(|x| x.as_str()).unwrap_or("")),
                    im.get("width").and_then(|x| x.as_u64()).unwrap_or(0),
                    im.get("height").and_then(|x| x.as_u64()).unwrap_or(0)
                );
            }
            if let Some(rows) = v.get("recipe_rows").and_then(|x| x.as_array()) {
                for r in rows {
                    if let Some(pair) = r.as_array()
                        && pair.len() >= 2
                    {
                        println!(
                            "RECIPE_ROW\t{}\t{}",
                            sanitize(pair[0].as_str().unwrap_or("")),
                            sanitize(pair[1].as_str().unwrap_or(""))
                        );
                    }
                }
            }
            if let Some(rows) = v.get("exif_rows").and_then(|x| x.as_array()) {
                for r in rows {
                    if let Some(pair) = r.as_array()
                        && pair.len() >= 2
                    {
                        println!(
                            "EXIF_ROW\t{}\t{}",
                            sanitize(pair[0].as_str().unwrap_or("")),
                            sanitize(pair[1].as_str().unwrap_or(""))
                        );
                    }
                }
            }
        }
        UiCmd::Diagnostics => {
            let v = call_daemon_or_local(cfg, "diagnostics", serde_json::json!({})).await?;
            if let Some(lines) = v.get("lines").and_then(|x| x.as_array()) {
                for l in lines {
                    if let Some(s) = l.as_str() {
                        println!("{s}");
                    }
                }
            }
        }
        UiCmd::Backups => {
            let v = call_daemon_or_local(cfg, "backups", serde_json::json!({})).await?;
            if let Some(items) = v.get("backups").and_then(|x| x.as_array()) {
                for it in items {
                    println!(
                        "BACKUP\t{}\t{}\t{}",
                        sanitize(it.get("name").and_then(|x| x.as_str()).unwrap_or("")),
                        it.get("size_bytes").and_then(|x| x.as_u64()).unwrap_or(0),
                        sanitize(it.get("path").and_then(|x| x.as_str()).unwrap_or(""))
                    );
                }
            }
        }
        UiCmd::SetSettings { auto_sync, import_format } => {
            let mut obj = serde_json::Map::new();
            if let Some(a) = auto_sync {
                obj.insert("auto_sync".into(), serde_json::json!(a));
            }
            if let Some(f) = import_format {
                obj.insert("import_format".into(), serde_json::json!(f));
            }
            let _ = call_daemon_or_local(cfg, "set_settings", serde_json::Value::Object(obj)).await?;
            println!("ok");
        }
        UiCmd::Stop => {
            let _ = call_daemon_or_local(cfg, "stop", serde_json::json!({})).await;
            println!("stopped");
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let mut cfg = Config::default();
    if let Some(p) = cli.photos_dir {
        cfg.photos_dir = p;
    }

    match cli.cmd {
        Cmd::Ui { action } => handle_ui(action, &cfg).await?,
        Cmd::Doctor => {
            let usb = list_usb_cameras();
            println!("Photos dir : {}", cfg.photos_dir.display());
            println!("B2 remote  : {}", cfg.b2_remote.as_deref().unwrap_or("(disabled)"));
            println!("USB cameras: {}", usb.len());
            for c in &usb {
                println!(
                    "  - {} (VID {:04x} PID {:04x}, bus {} addr {})",
                    c.product, c.vendor_id, c.product_id, c.bus_id, c.address
                );
            }
            match scan_ble_cameras(Duration::from_secs(2)).await {
                Ok(ble) => {
                    println!("BLE cameras: {}", ble.len());
                    for b in ble {
                        println!(
                            "  - {} [{}] paired={} connected={} advert={:?}",
                            b.name, b.address, b.paired, b.connected, b.advert
                        );
                    }
                }
                Err(e) => println!("BLE status : {e}"),
            }
        }
        Cmd::Compare => {
            let rows = Importer::compare(&Catalog::roll()[..2]).await;
            for r in rows {
                println!(
                    "{:<8} {:<28} XApp={:<5} Bridge={:<5} | {}",
                    r.id, r.fault, r.xapp_ok, r.bridge_ok, r.bridge
                );
            }
        }
        Cmd::Recipes => {
            let idx = PhotoIndex::open(&cfg.cache_dir)?;
            let groups = idx.recipe_groups(&cfg.photos_dir)?;
            if groups.is_empty() {
                println!("No Fujifilm recipes found in {}", cfg.photos_dir.display());
            } else {
                for (recipe, count, sample) in groups {
                    println!("{count:>4}x  {}  (sample: {sample})", recipe.text());
                }
            }
        }
        Cmd::ArchiveB2 { remote, dry_run } => {
            let summary = B2Archiver::archive(
                &cfg.photos_dir,
                &cfg.cache_dir,
                remote.as_deref().or(cfg.b2_remote.as_deref()),
                dry_run,
            )?;
            let folio_note = if !dry_run {
                let fs = FolioHandoff::reconcile_b2(
                    &cfg.photos_dir,
                    &cfg.cache_dir,
                    remote.as_deref().or(cfg.b2_remote.as_deref()),
                );
                if fs.ok { " · Folio synced" } else { "" }
            } else {
                ""
            };
            println!(
                "B2 archive {} ({}): scanned={} already={} uploaded={} ({}){}",
                summary.remote,
                if summary.dry_run { "dry-run" } else { "live" },
                summary.scanned,
                summary.already_archived,
                summary.uploaded,
                ByteFormat::string(summary.uploaded_bytes as usize),
                folio_note
            );
            if let Some(m) = summary.manifest_name {
                println!("Manifest: {m}");
            }
        }
        Cmd::OffloadRafs { remote, dry_run, only } => {
            let stems: Option<Vec<String>> = only.map(|s| {
                s.split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            });
            let summary = B2Archiver::offload_verified_rafs(
                &cfg.photos_dir,
                &cfg.cache_dir,
                remote.as_deref().or(cfg.b2_remote.as_deref()),
                dry_run,
                stems.as_deref(),
            )?;
            println!(
                "RAF offload ({}): checked={} freed={} skipped={} ({} reclaimed)",
                if summary.dry_run { "dry-run" } else { "live" },
                summary.checked,
                summary.verified_and_freed,
                summary.skipped_unverified,
                ByteFormat::string(summary.freed_bytes as usize)
            );
        }
        Cmd::FetchRaf { filename, remote } => {
            let summary = B2Archiver::fetch_offloaded_raf(
                &cfg.photos_dir,
                &cfg.cache_dir,
                remote.as_deref().or(cfg.b2_remote.as_deref()),
                &filename,
            )?;
            println!(
                "Downloaded {} ({}) from {} (sha256_verified={})",
                summary.filename,
                ByteFormat::string(summary.bytes as usize),
                summary.remote,
                summary.sha256_verified
            );
        }
        Cmd::SyncFolio => {
            let summary = FolioHandoff::sync_dir(&cfg.photos_dir);
            println!("{}", summary.message);
            if !summary.ok {
                std::process::exit(1);
            }
        }
        Cmd::Backup { out } => {
            let ble = scan_ble_cameras(Duration::from_secs(4)).await?;
            let target = ble.first().ok_or("No Fujifilm BLE camera found nearby")?;
            println!("Connecting over BLE to {} [{}]...", target.name, target.address);
            let gatt = LinuxBluezGatt::connect(&target.object_path, Duration::from_secs(15)).await?;
            let (name, data) = FujiBackup::run(
                &gatt,
                |got, _| eprint!("\rBackup: {got} bytes..."),
                |t, d| eprintln!("[BLE] {t}: {d}"),
            )
            .await?;
            gatt.disconnect().await;
            let dest_dir = out.unwrap_or(cfg.backups_dir);
            fs::create_dir_all(&dest_dir)?;
            let dest = dest_dir.join(&name);
            fs::write(&dest, &data)?;
            println!("\nSaved camera settings backup ({} bytes) -> {}", data.len(), dest.display());
        }
        Cmd::Browse { transport, latest } => {
            let (tr, link, mut wifi_mgr, ble_guard) =
                prepare_link(transport, &cli.host, cli.port, &cfg).await?;
            let photos = Arc::new(Mutex::new(Vec::<CardPhoto>::new()));
            let p_cb = photos.clone();
            let res = Importer::run(
                link,
                RunOptions {
                    live: true,
                    host: cli.host.clone(),
                    transport: tr,
                    latest,
                    preview: Some(Arc::new(move |p| p_cb.lock().unwrap().push(p))),
                    ..Default::default()
                },
                Arc::new(|_| {}),
            )
            .await;
            if let Some(g) = ble_guard {
                g.disconnect().await;
            }
            if let Some(mgr) = wifi_mgr.as_mut() {
                mgr.restore().await;
            }
            if !res.ok {
                eprintln!("Browse failed: {}", res.summary);
                std::process::exit(1);
            }
            let list = photos.lock().unwrap().clone();
            for pair in group_card_photos(&list) {
                println!(
                    "{:<12} {:<4} {:>8}  {}",
                    pair.stem,
                    pair.badge().unwrap_or("JPG"),
                    ByteFormat::string(pair.total_bytes()),
                    pair.captured.as_deref().unwrap_or("-")
                );
            }
        }
        Cmd::Import {
            transport,
            latest,
            format,
            resized_small,
            out,
        } => {
            let save_dir = out.unwrap_or_else(|| cfg.photos_dir.clone());
            let (tr, link, mut wifi_mgr, ble_guard) =
                prepare_link(transport, &cli.host, cli.port, &cfg).await?;
            let fmt = format.map(ImportFormat::from).unwrap_or(if tr == Transport::Usb {
                cfg.default_usb_format
            } else {
                cfg.default_wifi_format
            });
            let log = Arc::new(SessionLog::new(Some(&cfg.diagnostics_dir), "cli-import"));
            let log_cb = log.clone();
            let res = Importer::run(
                link,
                RunOptions {
                    live: true,
                    save_directory: Some(save_dir.clone()),
                    host: cli.host.clone(),
                    transport: tr,
                    latest,
                    format: fmt,
                    size: if resized_small {
                        ImportSize::Small
                    } else {
                        ImportSize::Original
                    },
                    transfer_timeout: Some(Duration::from_secs(30)),
                    progress: Some(Arc::new(|p| {
                        eprint!(
                            "\r[{}/{}] {} {} / {} ({:.1} MB/s)   ",
                            p.index + 1,
                            p.count,
                            p.name,
                            ByteFormat::string(p.got),
                            ByteFormat::string(p.total),
                            p.bytes_per_second / 1_048_576.0
                        );
                    })),
                    ..Default::default()
                },
                Arc::new(move |l| log_cb.append(l)),
            )
            .await;
            eprintln!();
            log.close();
            if let Some(g) = ble_guard {
                g.disconnect().await;
            }
            if let Some(mgr) = wifi_mgr.as_mut() {
                mgr.restore().await;
            }
            let report = Diagnostics::build(
                &log,
                if tr == Transport::Usb { "USB" } else { "Wi-Fi" },
                &cli.host,
                DeviceInfo::current("NixOS CLI", "cli"),
                res.clone(),
            );
            let _ = Diagnostics::save(&cfg.diagnostics_dir, &report);
            println!("{}", res.summary);
            if !res.ok {
                std::process::exit(1);
            }
        }
        Cmd::SpeedTest { transport } => {
            let (tr, link, mut wifi_mgr, ble_guard) =
                prepare_link(transport, &cli.host, cli.port, &cfg).await?;
            let res = Importer::run(
                link,
                RunOptions {
                    live: true,
                    host: cli.host.clone(),
                    transport: tr,
                    latest: Some(1),
                    benchmark: Some(vec![256 * 1024, 512 * 1024, 1_048_576, 2 * 1_048_576, 4 * 1_048_576]),
                    ..Default::default()
                },
                Arc::new(|_| {}),
            )
            .await;
            if let Some(g) = ble_guard {
                g.disconnect().await;
            }
            if let Some(mgr) = wifi_mgr.as_mut() {
                mgr.restore().await;
            }
            println!("{}", res.summary);
            if !res.ok {
                std::process::exit(1);
            }
        }
    }
    Ok(())
}

async fn prepare_link(
    transport: CliTransport,
    host: &str,
    port: u16,
    cfg: &Config,
) -> Result<
    (
        Transport,
        Arc<dyn ByteLink>,
        Option<LinuxWifiManager>,
        Option<LinuxBluezGatt>,
    ),
    Box<dyn std::error::Error>,
> {
    let resolved = match transport {
        CliTransport::Auto => {
            if !list_usb_cameras().is_empty() {
                CliTransport::Usb
            } else {
                CliTransport::Wifi
            }
        }
        other => other,
    };

    match resolved {
        CliTransport::Usb => {
            let usb = Arc::new(LinuxUsbCamera::new());
            Ok((
                Transport::Usb,
                Arc::new(UsbLink::new(usb, Duration::from_secs(20))),
                None,
                None,
            ))
        }
        CliTransport::Wifi => {
            let bind_iface = if host == Fuji::CAMERA_HOST {
                cfg.wifi_interface.clone()
            } else {
                None
            };
            Ok((
                Transport::Wifi,
                Arc::new(
                    TcpLink::new(host, port)
                        .with_bind_interface(bind_iface)
                        .with_timeouts(Duration::from_secs(8), Duration::from_secs(10)),
                ),
                None,
                None,
            ))
        }
        CliTransport::BleWifi => {
            let ble = scan_ble_cameras(Duration::from_secs(4)).await?;
            let cam = ble.first().ok_or("No Fujifilm camera advertising over BLE")?;
            eprintln!("Waking {} over BLE...", cam.name);
            let gatt = LinuxBluezGatt::connect(&cam.object_path, Duration::from_secs(15)).await?;
            let token = cam.advert.as_ref().and_then(|a| a.token.as_deref());
            let wifi = FujiWake::run(&gatt, token, |t, d| eprintln!("[BLE] {t}: {d}")).await?;
            eprintln!("Joining Wi-Fi {} via NetworkManager...", wifi.ssid);
            let mut mgr = LinuxWifiManager::new(cfg.wifi_interface.as_deref()).await?;
            let iface = mgr.join_camera(&wifi.ssid, &wifi.password).await?;
            let link: Arc<dyn ByteLink> = Arc::new(
                TcpLink::new(host, port)
                    .with_bind_interface(Some(iface))
                    .with_timeouts(Duration::from_secs(8), Duration::from_secs(10)),
            );
            Ok((Transport::Wifi, link, Some(mgr), Some(gatt)))
        }
        CliTransport::Auto => unreachable!(),
    }
}
