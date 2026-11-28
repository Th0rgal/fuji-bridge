use std::fs;
use std::sync::Arc;

use fuji_core::Fuji;
use fuji_daemon::Config;
use fuji_daemon::b2::{B2Archiver, PhotoIndex};
use fuji_daemon::server::{FujiDaemon, RpcRequest};
use fuji_daemon::thumbs::ThumbStore;
use image::{ImageBuffer, Rgba};
use tempfile::TempDir;

#[tokio::test]
async fn daemon_rpc_index_b2_dry_run_and_thumb_decode() {
    let tmp = TempDir::new().unwrap();
    let photos = tmp.path().join("photos");
    let cache = tmp.path().join("cache");
    fs::create_dir_all(&photos).unwrap();

    // Create a real tiny valid JPEG and a paired synthetic RAF
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(32, 20, |x, y| {
        Rgba([(x * 8) as u8, (y * 12) as u8, 128, 255])
    });
    let jpg_path = photos.join("DSCF1001.JPG");
    image::DynamicImage::ImageRgba8(img)
        .to_rgb8()
        .save(&jpg_path)
        .unwrap();

    let mut raf = vec![0u8; 4096];
    raf[..16].copy_from_slice(Fuji::RAF_MAGIC);
    let jpg_bytes = fs::read(&jpg_path).unwrap();
    let off = 160usize;
    raf[84..88].copy_from_slice(&(off as u32).to_be_bytes());
    raf[88..92].copy_from_slice(&(jpg_bytes.len() as u32).to_be_bytes());
    raf[off..off + jpg_bytes.len()].copy_from_slice(&jpg_bytes);
    let raf_path = photos.join("DSCF1001.RAF");
    fs::write(&raf_path, &raf).unwrap();

    // PhotoIndex indexes both files and caches SHA-256
    let idx = PhotoIndex::open(&cache).unwrap();
    let scanned = idx.scan_directory(&photos).unwrap();
    assert_eq!(scanned.len(), 2);
    assert!(scanned.iter().all(|p| p.sha256.len() == 64));

    // B2 dry-run computes manifest and lists both unarchived files without touching network
    let summary = B2Archiver::archive(
        &photos,
        &cache,
        Some("b2:th0rgal-archives/pictures/fuji"),
        true,
    )
    .unwrap();
    assert!(summary.dry_run);
    assert_eq!(summary.scanned, 2);
    assert_eq!(summary.uploaded, 2);
    assert!(summary.manifest_name.as_deref().unwrap().ends_with("-SHA256SUMS.txt"));

    // ThumbStore decodes both the JPEG and the RAF embedded preview JPEG into RGBA8
    let store = ThumbStore::new(&cache);
    let dec_jpg = store.decode_to_rgba(&jpg_path, 16).unwrap();
    assert_eq!(dec_jpg.width, 16);
    assert_eq!(dec_jpg.height, 10);
    assert_eq!(
        fs::metadata(&dec_jpg.rgba_path).unwrap().len() as u32,
        dec_jpg.width * dec_jpg.height * 4
    );
    let dec_raf = store.decode_to_rgba(&raf_path, 16).unwrap();
    assert_eq!(dec_raf.width, 16);
    assert_eq!(dec_raf.height, 10);

    // FujiDaemon JSON-RPC dispatch
    let mut cfg = Config::default();
    cfg.photos_dir = photos.clone();
    cfg.cache_dir = cache.clone();
    cfg.diagnostics_dir = tmp.path().join("diag");
    cfg.backups_dir = tmp.path().join("backups");
    cfg.b2_remote = Some("b2:th0rgal-archives/pictures/fuji".into());
    let daemon = Arc::new(FujiDaemon::new(cfg));

    let ping = daemon
        .dispatch(RpcRequest {
            id: serde_json::json!(1),
            method: "ping".into(),
            params: serde_json::Value::Null,
        })
        .await;
    assert!(ping.error.is_none());

    let lib = daemon
        .dispatch(RpcRequest {
            id: serde_json::json!(2),
            method: "library".into(),
            params: serde_json::Value::Null,
        })
        .await;
    assert!(lib.error.is_none(), "{:?}", lib.error);
    let res = lib.result.unwrap();
    assert_eq!(res["total_files"].as_u64(), Some(2));
    assert_eq!(res["pairs"].as_array().unwrap().len(), 1);
    assert_eq!(res["pairs"][0]["stem"].as_str(), Some("DSCF1001"));
}
