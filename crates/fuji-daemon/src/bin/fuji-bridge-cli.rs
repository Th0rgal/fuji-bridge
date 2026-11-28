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
use fuji_daemon::b2::{B2Archiver, PhotoIndex};
use fuji_daemon::ble_linux::{LinuxBluezGatt, scan_ble_cameras};
use fuji_daemon::usb_linux::{LinuxUsbCamera, list_usb_cameras};
use fuji_daemon::wifi_linux::LinuxWifiManager;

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
enum Cmd {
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
    /// Replay XApp vs Fuji Bridge fault-injection comparison against VirtualBody.
    Compare,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let mut cfg = Config::default();
    if let Some(p) = cli.photos_dir {
        cfg.photos_dir = p;
    }

    match cli.cmd {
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
            println!(
                "B2 archive {} ({}): scanned={} already={} uploaded={} ({})",
                summary.remote,
                if summary.dry_run { "dry-run" } else { "live" },
                summary.scanned,
                summary.already_archived,
                summary.uploaded,
                ByteFormat::string(summary.uploaded_bytes as usize)
            );
            if let Some(m) = summary.manifest_name {
                println!("Manifest: {m}");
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
