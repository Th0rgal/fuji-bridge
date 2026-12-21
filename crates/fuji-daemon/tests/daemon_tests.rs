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

#[tokio::test]
async fn safe_raf_offload_verifies_sha256_and_refetches_on_demand() {
    let tmp = TempDir::new().unwrap();
    let photos = tmp.path().join("photos");
    let cache = tmp.path().join("cache");
    let remote_store = tmp.path().join("fake_b2");
    fs::create_dir_all(&photos).unwrap();
    fs::create_dir_all(&remote_store).unwrap();

    // Paired JPEG + RAF (DSCF2001) and standalone RAF without JPEG (DSCF2002)
    let jpg_bytes = b"fake-jpeg-data-2001".to_vec();
    let raf1_bytes = b"FUJIFILMCCD-RAW-2001-payload-bytes".to_vec();
    let raf2_bytes = b"FUJIFILMCCD-RAW-2002-standalone".to_vec();
    let jpg1 = photos.join("DSCF2001.JPG");
    let raf1 = photos.join("DSCF2001.RAF");
    let raf2 = photos.join("DSCF2002.RAF");
    fs::write(&jpg1, &jpg_bytes).unwrap();
    fs::write(&raf1, &raf1_bytes).unwrap();
    fs::write(&raf2, &raf2_bytes).unwrap();

    let idx = PhotoIndex::open(&cache).unwrap();
    let scanned = idx.scan_directory(&photos).unwrap();
    assert_eq!(scanned.len(), 3);

    let remote = "b2:th0rgal-archives/pictures/fuji";

    // 1. Before archived_b2 is set, offload MUST refuse to delete anything.
    let s0 = B2Archiver::offload_verified_rafs_with(&photos, &cache, remote, false, None, |_, _, _| Ok(true))
        .unwrap();
    assert_eq!(s0.verified_and_freed, 0);
    assert_eq!(s0.skipped_unverified, 2);
    assert!(raf1.exists() && raf2.exists());

    // Mark both RAFs as archived_b2 = 1 in SQLite
    idx.mark_archived("DSCF2001.RAF", remote).unwrap();
    idx.mark_archived("DSCF2002.RAF", remote).unwrap();

    // 2. If remote SHA-256 verification returns false, offload MUST refuse to delete.
    let s1 = B2Archiver::offload_verified_rafs_with(&photos, &cache, remote, false, None, |_, _, _| Ok(false))
        .unwrap();
    assert_eq!(s1.verified_and_freed, 0);
    assert_eq!(s1.skipped_unverified, 2);
    assert!(raf1.exists() && raf2.exists());

    // 3. Dry-run with valid verification reports freed bytes without deleting local file.
    let s_dry = B2Archiver::offload_verified_rafs_with(&photos, &cache, remote, true, None, |_, _, _| Ok(true))
        .unwrap();
    assert_eq!(s_dry.verified_and_freed, 1); // DSCF2001 only (DSCF2002 has no local JPEG sibling)
    assert_eq!(s_dry.skipped_unverified, 1);
    assert!(raf1.exists());

    // 4. Live offload frees DSCF2001.RAF, keeps DSCF2001.JPG & standalone DSCF2002.RAF intact.
    fs::write(remote_store.join("DSCF2001.RAF"), &raf1_bytes).unwrap();
    let s_live = B2Archiver::offload_verified_rafs_with(&photos, &cache, remote, false, None, |name, sha, _| {
        let p = remote_store.join(name);
        if !p.exists() {
            return Ok(false);
        }
        let rsha = fuji_daemon::b2::sha256_file(&p)?;
        Ok(rsha.eq_ignore_ascii_case(sha))
    })
    .unwrap();
    assert_eq!(s_live.verified_and_freed, 1);
    assert_eq!(s_live.freed_bytes, raf1_bytes.len() as u64);
    assert!(!raf1.exists(), "verified RAF should be freed");
    assert!(jpg1.exists(), "sibling JPEG must stay intact");
    assert!(raf2.exists(), "standalone RAF without JPEG must stay intact");

    // Library RPC must surface raw_offloaded = true and raw_b2_name = "DSCF2001.RAF"
    let mut cfg = Config::default();
    cfg.photos_dir = photos.clone();
    cfg.cache_dir = cache.clone();
    cfg.diagnostics_dir = tmp.path().join("diag");
    cfg.backups_dir = tmp.path().join("backups");
    cfg.b2_remote = Some(remote.into());
    let daemon = Arc::new(FujiDaemon::new(cfg));
    let lib = daemon
        .dispatch(RpcRequest {
            id: serde_json::json!(10),
            method: "library".into(),
            params: serde_json::Value::Null,
        })
        .await;
    let res = lib.result.unwrap();
    assert_eq!(res["offloaded_rafs"].as_u64(), Some(1));
    let item2001 = res["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|it| it["stem"].as_str() == Some("DSCF2001"))
        .unwrap();
    assert_eq!(item2001["raw_offloaded"].as_bool(), Some(true));
    assert_eq!(item2001["raw_b2_name"].as_str(), Some("DSCF2001.RAF"));

    // 5. Corrupted re-fetch MUST fail SHA-256 verification and leave no partial file behind.
    let bad = B2Archiver::fetch_offloaded_raf_with(&photos, &cache, remote, "DSCF2001.RAF", |_, part| {
        fs::write(part, b"corrupted-bytes")?;
        Ok(())
    });
    assert!(bad.is_err());
    assert!(!raf1.exists());

    // 6. Valid re-fetch restores DSCF2001.RAF with sha256_verified = true and clears offloaded_local.
    let ok = B2Archiver::fetch_offloaded_raf_with(&photos, &cache, remote, "DSCF2001.RAF", |name, part| {
        fs::copy(remote_store.join(name), part)?;
        Ok(())
    })
    .unwrap();
    assert!(ok.sha256_verified);
    assert_eq!(ok.bytes, raf1_bytes.len() as u64);
    assert!(raf1.exists());
    assert_eq!(fs::read(&raf1).unwrap(), raf1_bytes);
    assert!(idx.list_offloaded_rafs().unwrap().is_empty());
}

#[tokio::test]
async fn daemon_persists_settings_and_reconciles_stems() {
    let tmp = TempDir::new().unwrap();
    let photos = tmp.path().join("photos");
    let cache = tmp.path().join("cache");
    fs::create_dir_all(&photos).unwrap();
    fs::write(photos.join("DSCF3001.JPG"), b"fake-jpg-3001").unwrap();

    let mut cfg = Config::default();
    cfg.photos_dir = photos.clone();
    cfg.cache_dir = cache.clone();
    cfg.diagnostics_dir = tmp.path().join("diag");
    cfg.backups_dir = tmp.path().join("backups");
    cfg.b2_remote = Some("b2:th0rgal-archives/pictures/fuji".into());
    let daemon = Arc::new(FujiDaemon::new(cfg.clone()));

    let s0 = daemon
        .dispatch(RpcRequest {
            id: serde_json::json!(1),
            method: "get_settings".into(),
            params: serde_json::Value::Null,
        })
        .await
        .result
        .unwrap();
    assert_eq!(s0["auto_sync"].as_bool(), Some(true));
    assert_eq!(s0["import_format"].as_str(), Some("jpg-raw"));

    let s1 = daemon
        .dispatch(RpcRequest {
            id: serde_json::json!(2),
            method: "set_settings".into(),
            params: serde_json::json!({ "auto_sync": false, "import_format": "jpg" }),
        })
        .await
        .result
        .unwrap();
    assert_eq!(s1["auto_sync"].as_bool(), Some(false));
    assert_eq!(s1["import_format"].as_str(), Some("jpg"));

    // Re-opening a fresh daemon instance must retain persisted settings from SQLite.
    let daemon2 = Arc::new(FujiDaemon::new(cfg));
    let st = daemon2
        .dispatch(RpcRequest {
            id: serde_json::json!(3),
            method: "status".into(),
            params: serde_json::Value::Null,
        })
        .await
        .result
        .unwrap();
    assert_eq!(st["auto_sync"].as_bool(), Some(false));
    assert_eq!(st["import_format"].as_str(), Some("jpg"));

    // Stem reconciliation marks matching local photo archived_b2 = 1.
    let idx = PhotoIndex::open(&cache).unwrap();
    let scanned = idx.scan_directory(&photos).unwrap();
    assert_eq!(scanned.len(), 1);
    assert!(!scanned[0].archived_b2);
    let updated = idx
        .mark_archived_by_stem("dscf3001", "b2:th0rgal-archives/pictures/fuji")
        .unwrap();
    assert_eq!(updated, 1);
    let scanned2 = idx.scan_directory(&photos).unwrap();
    assert!(scanned2[0].archived_b2);
}
