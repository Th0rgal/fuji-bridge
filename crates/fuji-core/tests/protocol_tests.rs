use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use fuji_core::ble::{BackupError, FujiBackup};
use fuji_core::bytes::le;
use fuji_core::{
    BleError, ByteFormat, ByteLink, CameraWifi, CardFrame, CardPhoto, Catalog, ClientKind,
    DeviceInfo, Diagnostics, Exif, Faults, FileCheck, FrameKind, Fuji, FujiAdvert, FujiAdvertKind,
    FujiArray, FujiBle, FujiEvents, FujiWake, GattClient, GattError, ImportFormat, ImportSize,
    Importer, LinkError, ObjectInfo, Packets, PartFile, PtpCamera, PtpString, RecipeReader,
    RunControl, RunOptions, SessionLog, TcpLink, TraceLine, Transport, UsbLink, VirtualBody,
    VirtualLink, battery_fraction, group_card_photos, group_local_files,
};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

fn jpeg_shaped(mut data: Vec<u8>) -> Vec<u8> {
    if data.len() >= 4 {
        data[0] = 0xff;
        data[1] = 0xd8;
        let n = data.len();
        data[n - 2] = 0xff;
        data[n - 1] = 0xd9;
    }
    data
}

fn raf_shaped(total: usize, embedded_jpeg: Option<&[u8]>) -> Vec<u8> {
    let mut data = vec![0u8; total.max(256)];
    data[..16].copy_from_slice(Fuji::RAF_MAGIC);
    if let Some(jpg) = embedded_jpeg {
        let offset = 160usize;
        if offset + jpg.len() <= data.len() {
            data[84..88].copy_from_slice(&(offset as u32).to_be_bytes());
            data[88..92].copy_from_slice(&(jpg.len() as u32).to_be_bytes());
            data[offset..offset + jpg.len()].copy_from_slice(jpg);
        }
    }
    data
}

// ---------- Session & Packet tests ----------

#[tokio::test]
async fn bridge_survives_flaky_init_and_stall() {
    let frames: Vec<CardFrame> = Catalog::roll()
        .into_iter()
        .filter(|f| f.handle == 1 || f.handle == 5)
        .collect();
    let faults = Faults {
        flaky_handshake: true,
        require_ok: true,
        stall_chunk: true,
        lie_about_size: true,
        impatient_open: false,
    };
    let control = RunControl::new(true);
    let body = VirtualBody::new(faults, control.clone(), frames.clone());
    let link: Arc<dyn ByteLink> = Arc::new(VirtualLink::new(body));
    let res = Importer::run(
        link,
        RunOptions {
            kind: ClientKind::Bridge,
            frames,
            faults,
            control,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(res.ok, "{}", res.summary);
    assert_eq!(res.reason, "imported");
    let alley = res.files.iter().find(|f| f.handle == 1).unwrap();
    assert_eq!(alley.state, "full");
    assert_eq!(alley.got, alley.total);
}

#[tokio::test]
async fn xapp_stops_on_init_fail_stall_and_size_lie() {
    let roll = Catalog::roll();

    // Init fail
    let f1 = Faults {
        flaky_handshake: true,
        ..Faults::NONE
    };
    let c1 = RunControl::new(true);
    let b1 = VirtualBody::new(f1, c1.clone(), vec![roll[0].clone()]);
    let r1 = Importer::run(
        Arc::new(VirtualLink::new(b1)),
        RunOptions {
            kind: ClientKind::XApp,
            frames: vec![roll[0].clone()],
            faults: f1,
            control: c1,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(!r1.ok);
    assert_eq!(r1.reason, "init-fail");

    // Stall
    let f2 = Faults {
        stall_chunk: true,
        ..Faults::NONE
    };
    let c2 = RunControl::new(true);
    let b2 = VirtualBody::new(f2, c2.clone(), vec![roll[0].clone(), roll[1].clone()]);
    let r2 = Importer::run(
        Arc::new(VirtualLink::new(b2)),
        RunOptions {
            kind: ClientKind::XApp,
            frames: vec![roll[0].clone(), roll[1].clone()],
            faults: f2,
            control: c2,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert_eq!(r2.reason, "stall");
    assert_eq!(r2.files[1].state, "lost");

    // Size lie
    let f3 = Faults {
        lie_about_size: true,
        ..Faults::NONE
    };
    let c3 = RunControl::new(true);
    let b3 = VirtualBody::new(f3, c3.clone(), vec![roll[0].clone()]);
    let r3 = Importer::run(
        Arc::new(VirtualLink::new(b3)),
        RunOptions {
            kind: ClientKind::XApp,
            frames: vec![roll[0].clone()],
            faults: f3,
            control: c3,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert_eq!(r3.reason, "truncated");
    assert_eq!(r3.files[0].state, "partial");
    assert_eq!(r3.files[0].got, 102_400);
}

#[tokio::test]
async fn compare_isolates_faults() {
    let rows = Importer::compare(&Catalog::roll()[..2]).await;
    assert_eq!(rows.len(), 5);
    for id in ["flaky", "ok", "stall", "size", "settle"] {
        let row = rows.iter().find(|r| r.id == id).unwrap();
        assert!(!row.xapp_ok, "{id}");
        assert!(row.bridge_ok, "{id}");
    }
}

#[test]
fn packet_and_event_wire_layouts() {
    let pkt = Packets::init_command("Fuji Bridge");
    assert_eq!(pkt.len(), 82);
    assert_eq!(le::u32_at(&pkt, 0), 0x52);
    assert_eq!(le::u32_at(&pkt, 4), 1);
    assert_eq!(le::u32_at(&pkt, 8), Fuji::VERSION);
    assert_eq!(le::u32_at(&pkt, 12), 0x5d48_a5ad);
    assert_eq!(pkt[28], b'F');
    assert_eq!(pkt[29], 0);
    assert_eq!(pkt[50], 0);

    // Events D222 first, DF00 second
    let mut ev = vec![0u8; 14];
    le::put16(&mut ev, 0, 2);
    le::put16(&mut ev, 2, (Fuji::OBJECT_COUNT & 0xffff) as u16);
    le::put32(&mut ev, 4, 6);
    le::put16(&mut ev, 8, (Fuji::CAMERA_STATE & 0xffff) as u16);
    le::put32(&mut ev, 10, 0);
    assert_eq!(FujiEvents::value(&ev, Fuji::CAMERA_STATE), Some(0));
    assert_eq!(FujiEvents::value(&ev, Fuji::OBJECT_COUNT), Some(6));

    // ObjectInfo unaligned size at 13, PTP string filename at 52
    let info = ObjectInfo::payload("DSCF4418.JPG", 2_400_000, Fuji::PARTIAL_MAX);
    assert_eq!(ObjectInfo::compressed_size(&info), Some(2_400_000));
    assert_eq!(le::u32_at(&info, 13), 2_400_000);
    assert_ne!(le::u32_at(&info, 12), 2_400_000);
    assert_eq!(ObjectInfo::filename(&info).as_deref(), Some("DSCF4418.JPG"));

    // Handles & PTP string round-trip
    assert_eq!(FujiArray::handles(&FujiArray::encode(&[4, 9])), vec![4, 9]);
    assert_eq!(FujiArray::handles(&FujiArray::encode(&[])), Vec::<u32>::new());
    assert_eq!(
        PtpString::decode(&PtpString::encode("DSCF4418.JPG")).as_deref(),
        Some("DSCF4418.JPG")
    );
    assert_eq!(PtpString::decode(&[]), None);
    assert_eq!(PtpString::decode(&[0]), None);
}

#[tokio::test]
async fn partial_windows_fallback_d227_resize_and_eof() {
    let frames = Catalog::roll()[..2].to_vec();

    // 1. Standard 1MB windows + ObjectSize (D227 stays 0)
    let c = RunControl::new(true);
    let b = VirtualBody::new(Faults::NONE, c.clone(), vec![frames[0].clone()]);
    let r = Importer::run(
        Arc::new(VirtualLink::new(b.clone())),
        RunOptions {
            frames: vec![frames[0].clone()],
            control: c,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(r.ok);
    let offsets: Vec<usize> = b.partials().into_iter().map(|p| p.offset).collect();
    assert_eq!(offsets, vec![0, 0x10_0000, 0x20_0000]);
    assert_eq!(b.info_seen()[0].compress, 2);
    assert_eq!(b.info_seen()[0].correct, 0);
    assert_eq!(b.compress_small(), 0);

    // 2. Fallback to D227 when body does not answer ObjectSize
    let faults = Faults {
        lie_about_size: true,
        ..Faults::NONE
    };
    let c2 = RunControl::new(true);
    let b2 = VirtualBody::new(faults, c2.clone(), frames.clone());
    b2.set_answers_object_size(false);
    let r2 = Importer::run(
        Arc::new(VirtualLink::new(b2.clone())),
        RunOptions {
            frames: frames.clone(),
            faults,
            control: c2,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(r2.ok);
    assert_eq!(
        b2.info_seen().iter().map(|i| i.reported).collect::<Vec<_>>(),
        vec![102_400, frames[0].bytes, frames[1].bytes]
    );
    assert_eq!(b2.correct_size(), 0);

    // 3. Resized import shorter than announced ends cleanly instead of looping
    let c3 = RunControl::new(true);
    let b3 = VirtualBody::new(Faults::NONE, c3.clone(), frames.clone());
    b3.set_announces_original_when_resizing(true);
    let r3 = Importer::run(
        Arc::new(VirtualLink::new(b3.clone())),
        RunOptions {
            frames: frames.clone(),
            control: c3,
            size: ImportSize::Small,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(r3.ok, "{}", r3.summary);
    assert_eq!(
        r3.files.iter().map(|f| f.got).collect::<Vec<_>>(),
        frames.iter().map(|f| f.bytes / 8).collect::<Vec<_>>()
    );
    assert!(b3.partials().len() < 12);
    assert_eq!(b3.compress_small(), 0);
    assert_eq!(b3.correct_size(), 0);
}

#[tokio::test]
async fn fast_object_props_kept_session_and_newest_first_sorting() {
    let frames = vec![
        CardFrame {
            handle: 2,
            name: "DSCF0002.JPG".into(),
            bytes: 400_000,
            recipe: String::new(),
        },
        CardFrame {
            handle: 4,
            name: "DSCF0004.JPG".into(),
            bytes: 400_000,
            recipe: String::new(),
        },
        CardFrame {
            handle: 9,
            name: "DSCF0009.JPG".into(),
            bytes: 400_000,
            recipe: String::new(),
        },
    ];
    let c = RunControl::new(true);
    let b = VirtualBody::new(Faults::NONE, c.clone(), frames.clone());
    b.set_listed_handles(Some(vec![9, 4, 2]));
    b.set_answers_object_props(true);
    let link: Arc<dyn ByteLink> = Arc::new(VirtualLink::new(b.clone()));

    let previews = Arc::new(Mutex::new(Vec::<CardPhoto>::new()));
    let p_clone = previews.clone();
    let (res, live) = Importer::session(
        link.clone(),
        RunOptions {
            live: true,
            latest: Some(2),
            control: c.clone(),
            keep_open: true,
            preview: Some(Arc::new(move |p| p_clone.lock().unwrap().push(p))),
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(res.ok, "{}", res.summary);
    let live = live.expect("session should stay open");
    assert_eq!(b.open_tids(), vec![1]);
    assert!(b.info_seen().is_empty(), "should skip GetObjectInfo via fast props");
    assert_eq!(
        previews
            .lock()
            .unwrap()
            .iter()
            .map(|p| p.handle)
            .collect::<Vec<_>>(),
        vec![9, 4]
    );
    assert!(Importer::probe(&live).await);

    // Reuse kept session for actual import without a second handshake
    let lines = Arc::new(Mutex::new(Vec::<TraceLine>::new()));
    let l_clone = lines.clone();
    let (res2, live2) = Importer::session(
        live.link.clone(),
        RunOptions {
            live: true,
            only: Some(HashSet::from([9])),
            control: c,
            keep_open: true,
            reuse: Some(live),
            ..Default::default()
        },
        Arc::new(move |l| l_clone.lock().unwrap().push(l)),
    )
    .await;
    assert!(res2.ok, "{}", res2.summary);
    assert!(live2.is_some());
    assert_eq!(b.open_tids(), vec![1]);
    assert!(lines.lock().unwrap().iter().any(|l| l.title == "Session reused"));
    assert!(!lines.lock().unwrap().iter().any(|l| l.op == "init"));
}

#[tokio::test]
async fn part_file_resume_integrity_realign_and_speed_test() {
    let dir = TempDir::new().unwrap();
    let frame = Catalog::roll()[0].clone();

    // Pre-seed 1.5 MB + 100 unaligned bytes in `.part`
    let kept = 3 * 512 * 1024 + 100;
    let part_path = dir.path().join(PartFile::part_name(&frame.name, frame.bytes));
    let mut head = vec![0u8; kept];
    head[0] = 0xff;
    head[1] = 0xd8;
    fs::write(&part_path, &head).unwrap();

    // Also add a stale part for another size
    let stale_path = dir
        .path()
        .join(PartFile::part_name(&frame.name, frame.bytes / 8));
    fs::write(&stale_path, vec![0u8; 4096]).unwrap();

    let c = RunControl::new(true);
    let b = VirtualBody::new(Faults::NONE, c.clone(), vec![frame.clone()]);
    b.set_short_window(Some(123_457)); // odd short window -> must realign to 512B
    let lines = Arc::new(Mutex::new(Vec::<TraceLine>::new()));
    let l_clone = lines.clone();
    let res = Importer::run(
        Arc::new(VirtualLink::new(b.clone())),
        RunOptions {
            frames: vec![frame.clone()],
            save_directory: Some(dir.path().to_path_buf()),
            control: c.clone(),
            ..Default::default()
        },
        Arc::new(move |l| l_clone.lock().unwrap().push(l)),
    )
    .await;
    assert!(res.ok, "{}", res.summary);
    assert_eq!(b.partials()[0].offset, 3 * 512 * 1024);
    assert!(b.partials().iter().all(|p| p.offset % 512 == 0));
    assert!(!part_path.exists());
    assert!(!stale_path.exists());
    let final_path = dir.path().join(&frame.name);
    assert_eq!(fs::metadata(&final_path).unwrap().len() as usize, frame.bytes);
    assert!(FileCheck::jpeg_complete(&final_path));
    let trace = lines.lock().unwrap().clone();
    assert_eq!(
        Diagnostics::transfer_stat(&trace).unwrap().resumed_bytes,
        3 * 512 * 1024
    );

    // Speed test reads windows without writing to disk
    let dir2 = TempDir::new().unwrap();
    let b2 = VirtualBody::new(Faults::NONE, c.clone(), vec![frame.clone()]);
    let sizes = vec![512 * 1024, 1_048_576];
    let l2 = Arc::new(Mutex::new(Vec::<TraceLine>::new()));
    let l2c = l2.clone();
    let r2 = Importer::run(
        Arc::new(VirtualLink::new(b2.clone())),
        RunOptions {
            frames: vec![frame.clone()],
            save_directory: Some(dir2.path().to_path_buf()),
            benchmark: Some(sizes.clone()),
            control: c,
            ..Default::default()
        },
        Arc::new(move |l| l2c.lock().unwrap().push(l)),
    )
    .await;
    assert!(r2.ok);
    assert_eq!(r2.reason, "benchmarked");
    assert!(!dir2.path().join(&frame.name).exists());
    let bench = Diagnostics::transfer_stat(&l2.lock().unwrap()).unwrap().bench;
    assert_eq!(
        bench.iter().map(|b| b.window.as_str()).collect::<Vec<_>>(),
        vec![ByteFormat::string(512 * 1024), ByteFormat::string(1_048_576)]
    );
}

#[tokio::test]
async fn jpeg_and_raf_pairs_import_filter_and_grouping() {
    let dir = TempDir::new().unwrap();
    let frames = vec![
        CardFrame {
            handle: 10,
            name: "DSCF4418.JPG".into(),
            bytes: 300_000,
            recipe: String::new(),
        },
        CardFrame {
            handle: 11,
            name: "DSCF4418.RAF".into(),
            bytes: 600_000,
            recipe: String::new(),
        },
        CardFrame {
            handle: 12,
            name: "DSCF4419.JPG".into(),
            bytes: 250_000,
            recipe: String::new(),
        },
    ];

    // 1. JPG only skips the .RAF
    let c = RunControl::new(true);
    let b = VirtualBody::new(Faults::NONE, c.clone(), frames.clone());
    let r_jpg = Importer::run(
        Arc::new(VirtualLink::new(b.clone())),
        RunOptions {
            live: true,
            save_directory: Some(dir.path().to_path_buf()),
            format: ImportFormat::JpgOnly,
            control: c.clone(),
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(r_jpg.ok, "{}", r_jpg.summary);
    assert!(dir.path().join("DSCF4418.JPG").exists());
    assert!(!dir.path().join("DSCF4418.RAF").exists());
    assert!(dir.path().join("DSCF4419.JPG").exists());

    // 2. JPG + RAW fetches the missing .RAF and skips already-here JPGs
    let b2 = VirtualBody::new(Faults::NONE, c.clone(), frames.clone());
    let r_both = Importer::run(
        Arc::new(VirtualLink::new(b2.clone())),
        RunOptions {
            live: true,
            save_directory: Some(dir.path().to_path_buf()),
            format: ImportFormat::JpgAndRaw,
            control: c,
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(r_both.ok, "{}", r_both.summary);
    let raf_path = dir.path().join("DSCF4418.RAF");
    assert!(raf_path.exists());
    assert!(FileCheck::raf_complete(&raf_path, Some(600_000)));

    // 3. Local & card grouping produces 2 logical pairs (DSCF4419 JPG, DSCF4418 J+R)
    let local_paths: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let pairs = group_local_files(&local_paths);
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].stem, "DSCF4419");
    assert_eq!(pairs[0].badge(), None);
    assert_eq!(pairs[1].stem, "DSCF4418");
    assert_eq!(pairs[1].badge(), Some("J+R"));
    assert!(pairs[1].is_pair());

    let card_photos = vec![
        CardPhoto {
            handle: 10,
            name: "DSCF4418.JPG".into(),
            bytes: 300_000,
            captured: Some("20261128T120000".into()),
            thumb: vec![],
            orientation: 1,
        },
        CardPhoto {
            handle: 11,
            name: "DSCF4418.RAF".into(),
            bytes: 600_000,
            captured: None,
            thumb: vec![],
            orientation: 1,
        },
    ];
    let card_pairs = group_card_photos(&card_photos);
    assert_eq!(card_pairs.len(), 1);
    assert_eq!(card_pairs[0].handles(), vec![10, 11]);
    assert_eq!(card_pairs[0].handles_for_format(ImportFormat::RawOnly), vec![11]);
    assert_eq!(FrameKind::from_filename("DSCF4418.RAF"), FrameKind::Raf);
}

// ---------- USB PTP tests ----------

struct FakeUsbCamera {
    files: Vec<(u32, String, Vec<u8>)>,
    folders: Vec<u32>,
    state: Mutex<FakeUsbState>,
}

#[derive(Default)]
struct FakeUsbState {
    reads: Vec<(u32, usize, usize)>,
    codes: Vec<u16>,
    short_window: Option<usize>,
}

impl FakeUsbCamera {
    fn new(specs: &[(u32, &str, usize)]) -> Arc<Self> {
        let files = specs
            .iter()
            .map(|&(h, name, len)| {
                let bytes = (0..len)
                    .map(|i| (i.wrapping_mul(31).wrapping_add(h as usize)) as u8)
                    .collect();
                (h, name.to_string(), jpeg_shaped(bytes))
            })
            .collect();
        Arc::new(Self {
            files,
            folders: vec![1, 2],
            state: Mutex::new(FakeUsbState::default()),
        })
    }
}

#[async_trait]
impl PtpCamera for FakeUsbCamera {
    async fn open_session(&self, _timeout: Duration) -> Result<(), LinkError> {
        Ok(())
    }

    async fn send(&self, command: &[u8], _out: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>), LinkError> {
        let code = Packets::ptp_code(command);
        let tid = Packets::ptp_tid(command);
        let params: Vec<u32> = command[12..]
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        let mut st = self.state.lock().unwrap();
        st.codes.push(code);
        let reply = |data: Vec<u8>, rc: u16| Ok((data, Packets::response(code, tid, rc)));
        match code {
            Fuji::GET_DEVICE_INFO => reply(vec![0u8; 40], Fuji::OK),
            Fuji::GET_OBJECT_HANDLES => {
                let mut all = self.folders.clone();
                all.extend(self.files.iter().map(|f| f.0));
                reply(FujiArray::encode(&all), Fuji::OK)
            }
            Fuji::GET_OBJECT_INFO => {
                let h = params.first().copied().unwrap_or(0);
                let mut info = vec![0u8; 208];
                if self.folders.contains(&h) {
                    le::put16(&mut info, 4, 0x3001);
                    return reply(info, Fuji::OK);
                }
                let Some(file) = self.files.iter().find(|f| f.0 == h) else {
                    return reply(Vec::new(), Fuji::INVALID_OBJECT);
                };
                le::put16(&mut info, 4, 0x3801);
                le::put32(&mut info, 8, file.2.len() as u32);
                let encoded = PtpString::encode(&file.1);
                info[52..52 + encoded.len()].copy_from_slice(&encoded);
                reply(info, Fuji::OK)
            }
            Fuji::GET_THUMB => reply(vec![0xff, 0xd8, 0, 0, 0xff, 0xd9], Fuji::OK),
            Fuji::GET_PARTIAL => {
                let h = params[0];
                let Some(file) = self.files.iter().find(|f| f.0 == h) else {
                    return reply(Vec::new(), Fuji::INVALID_OBJECT);
                };
                let offset = params[1] as usize;
                let mut ask = params[2] as usize;
                if let Some(short) = st.short_window.take() {
                    ask = short;
                }
                st.reads.push((h, offset, ask));
                let end = file.2.len().min(offset + ask);
                reply(file.2[offset..end].to_vec(), Fuji::OK)
            }
            Fuji::GET_PROP | Fuji::SET_PROP => reply(Vec::new(), Fuji::DEVICE_PROP_NOT_SUPPORTED),
            _ => reply(Vec::new(), Fuji::OK),
        }
    }
}

#[tokio::test]
async fn usb_import_plain_ptp_and_512b_realignment() {
    let camera = FakeUsbCamera::new(&[
        (10, "DSCF0010.JPG", 2_500_001),
        (11, "DSCF0011.JPG", 300_000),
        (12, "DSCF0012.JPG", 1_048_576),
    ]);
    camera.state.lock().unwrap().short_window = Some(777_777);
    let dir = TempDir::new().unwrap();
    let link: Arc<dyn ByteLink> = Arc::new(UsbLink::new(camera.clone(), Duration::from_secs(5)));
    let res = Importer::run(
        link,
        RunOptions {
            live: true,
            save_directory: Some(dir.path().to_path_buf()),
            transport: Transport::Usb,
            latest: Some(3),
            ..Default::default()
        },
        Arc::new(|_| {}),
    )
    .await;
    assert!(res.ok, "{}", res.summary);
    assert_eq!(
        res.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        vec!["DSCF0012.JPG", "DSCF0011.JPG", "DSCF0010.JPG"]
    );
    for (_, name, bytes) in &camera.files {
        assert_eq!(&fs::read(dir.path().join(name)).unwrap(), bytes, "{name}");
    }
    let st = camera.state.lock().unwrap();
    assert!(!st.codes.contains(&Fuji::OPEN_SESSION));
    assert!(!st.codes.contains(&Fuji::SET_PROP));
    assert!(!st.codes.contains(&Fuji::GET_PROP));
    assert!(st.reads.iter().all(|r| r.1 % 512 == 0));
}

// ---------- BLE wake & settings backup tests ----------

struct FakeGatt {
    secure: bool,
    status: Vec<u8>,
    ssid: Vec<u8>,
    password: Vec<u8>,
    answer: Option<Vec<u8>>,
    state: Mutex<FakeGattState>,
}

#[derive(Default)]
struct FakeGattState {
    stale: Option<Vec<u8>>,
    busy_first: usize,
    pending_pairing: usize,
    steps: Vec<String>,
    written: HashMap<Uuid, Vec<u8>>,
    subscribed: Vec<(Uuid, bool)>,
}

impl FakeGatt {
    fn new() -> Self {
        let mut ssid = b"FUJIFILM-X100VI-1D7B8".to_vec();
        ssid.resize(32, 0);
        let mut password = b"s3cretpass".to_vec();
        password.resize(20, 0);
        Self {
            secure: true,
            status: vec![0x07, 0x96, 0x00, 0x00],
            ssid,
            password,
            answer: Some(vec![0x01, 0x00]),
            state: Mutex::new(FakeGattState::default()),
        }
    }
}

#[async_trait]
impl GattClient for FakeGatt {
    async fn has(&self, c: Uuid) -> bool {
        if c == FujiBle::SECURE_STATUS {
            self.secure
        } else {
            true
        }
    }

    async fn read(&self, c: Uuid) -> Result<Vec<u8>, GattError> {
        let mut st = self.state.lock().unwrap();
        if c == FujiBle::SECURE_STATUS && st.pending_pairing > 0 {
            st.pending_pairing -= 1;
            return Err(GattError::PairingPending);
        }
        st.steps.push(format!("read {c}"));
        Ok(if c == FujiBle::SECURE_STATUS {
            self.status.clone()
        } else if c == FujiBle::SSID {
            self.ssid.clone()
        } else if c == FujiBle::PASSWORD {
            self.password.clone()
        } else {
            Vec::new()
        })
    }

    async fn write(&self, c: Uuid, value: &[u8]) -> Result<(), GattError> {
        let mut st = self.state.lock().unwrap();
        st.steps.push(format!("write {c}"));
        st.written.insert(c, value.to_vec());
        Ok(())
    }

    async fn subscribe(&self, c: Uuid, indication: bool) {
        self.state.lock().unwrap().subscribed.push((c, indication));
    }

    async fn next_value(&self, c: Uuid, timeout: Duration) -> Option<Vec<u8>> {
        let mut st = self.state.lock().unwrap();
        if timeout.is_zero() {
            return st.stale.take();
        }
        st.steps.push(format!("wait {c}"));
        st.written.get(&FujiBle::WIFI_WAKE)?;
        if st.busy_first > 0 {
            st.busy_first -= 1;
            return Some(vec![0x00, 0x00]);
        }
        self.answer.clone()
    }
}

#[tokio::test]
async fn ble_advert_wake_pairing_and_busy_retry() {
    let mfg = [0xd8, 0x04, 0x01, b'1', b'D', b'7', b'B', b'8', 0x00];
    let adv = FujiAdvert::parse(&mfg, &[FujiBle::RECONNECT_ADVERT]).unwrap();
    assert_eq!(adv.kind, FujiAdvertKind::Reconnect);
    assert_eq!(adv.tag, "1D7B8");
    assert!(FujiAdvert::parse(&[0x4c, 0x00, 0x02], &[]).is_none());

    let basic = FujiAdvert::parse(&[0xd8, 0x04, 0x02, 0xde, 0xad, 0xbe, 0xef], &[]).unwrap();
    assert_eq!(basic.kind, FujiAdvertKind::BasicPairing);
    assert_eq!(basic.token.as_deref(), Some(&[0xde, 0xad, 0xbe, 0xef][..]));

    let gatt = FakeGatt::new();
    gatt.state.lock().unwrap().stale = Some(vec![0x00, 0x00]);
    gatt.state.lock().unwrap().busy_first = 1;
    let wifi = FujiWake::run(&gatt, None, |_, _| {}).await.unwrap();
    assert_eq!(
        wifi,
        CameraWifi {
            ssid: "FUJIFILM-X100VI-1D7B8".into(),
            password: "s3cretpass".into()
        }
    );
    let st = gatt.state.lock().unwrap();
    assert_eq!(st.subscribed.len(), FujiBle::SUBSCRIPTIONS.len());
    assert_eq!(st.subscribed[0], (FujiBle::INDICATION_1, true));
    assert_eq!(st.subscribed[2], (FujiBle::NOTIFICATION_1, false));
    assert_eq!(
        st.written.get(&FujiBle::SECURE_STATUS).map(Vec::as_slice),
        Some(&[0x07, 0x96, 0x00, 0x20][..])
    );
    assert_eq!(
        st.written.get(&FujiBle::WIFI_WAKE).map(Vec::as_slice),
        Some(&[0x03, 0x00][..])
    );

    // Busy 3 times returns BleError::Busy
    let mut busy_gatt = FakeGatt::new();
    busy_gatt.answer = Some(vec![0x00, 0x00]);
    let err = FujiWake::run(&busy_gatt, None, |_, _| {}).await.unwrap_err();
    assert_eq!(err, BleError::Busy);
}

struct FakeBackupCamera {
    ready: u8,
    chunks: Vec<Vec<u8>>,
    information: Vec<u8>,
    state: Mutex<FakeBackupState>,
}

#[derive(Default)]
struct FakeBackupState {
    writes: Vec<(Uuid, Vec<u8>)>,
    states: Vec<Vec<u8>>,
    read_idx: usize,
}

impl FakeBackupCamera {
    fn chunk(seq: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + payload.len());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }
}

#[async_trait]
impl GattClient for FakeBackupCamera {
    async fn has(&self, _: Uuid) -> bool {
        true
    }
    async fn subscribe(&self, _: Uuid, _: bool) {}
    async fn write(&self, c: Uuid, value: &[u8]) -> Result<(), GattError> {
        let mut st = self.state.lock().unwrap();
        st.writes.push((c, value.to_vec()));
        if c == FujiBle::FILE_INDEX {
            st.states = (0..self.chunks.len())
                .map(|i| vec![if i == 0 { 1 } else { 2 }, 0, (i & 0xff) as u8, 0])
                .collect();
            st.states.push(vec![3, 0, 0, 0]);
        }
        Ok(())
    }
    async fn next_value(&self, c: Uuid, _: Duration) -> Option<Vec<u8>> {
        if c == FujiBle::BACKUP_STATE {
            return Some(vec![self.ready, 0]);
        }
        if c == FujiBle::FILE_TRANSACTION_STATE {
            let mut st = self.state.lock().unwrap();
            if !st.states.is_empty() {
                return Some(st.states.remove(0));
            }
        }
        None
    }
    async fn read(&self, c: Uuid) -> Result<Vec<u8>, GattError> {
        if c == FujiBle::FILE_INFORMATION {
            return Ok(self.information.clone());
        }
        let mut st = self.state.lock().unwrap();
        let idx = st.read_idx;
        st.read_idx += 1;
        Ok(self.chunks[idx].clone())
    }
}

#[tokio::test]
async fn settings_backup_reassembles_verifies_checksum_and_rejects_corruption() {
    let first = vec![7u8; 120];
    let last = vec![1u8, 2, 3, 4];
    let sum: u16 = first
        .iter()
        .chain(last.iter())
        .map(|&b| b as u32)
        .sum::<u32>() as u16;
    let mut last_with_sum = last.clone();
    last_with_sum.extend_from_slice(&sum.to_le_bytes());

    let mut info = b"backup.dat".to_vec();
    info.resize(40, 0);
    info.extend_from_slice(&124u32.to_le_bytes());

    let cam = FakeBackupCamera {
        ready: 1,
        chunks: vec![
            FakeBackupCamera::chunk(0, &first),
            FakeBackupCamera::chunk(0xffff, &last_with_sum),
        ],
        information: info,
        state: Mutex::new(FakeBackupState::default()),
    };
    let (name, data) = FujiBackup::run(&cam, |_, _| {}, |_, _| {}).await.unwrap();
    assert_eq!(name, "backup.dat");
    assert_eq!(data.len(), 124);
    assert_eq!(&data[..120], &first[..]);
    assert_eq!(&data[120..], &last[..]);

    // Corrupted checksum fails and writes result 0
    let bad = FakeBackupCamera {
        ready: 1,
        chunks: vec![FakeBackupCamera::chunk(0xffff, &[9, 9, 0x00, 0x00])],
        information: Vec::new(),
        state: Mutex::new(FakeBackupState::default()),
    };
    let err = FujiBackup::run(&bad, |_, _| {}, |_, _| {}).await.unwrap_err();
    assert!(matches!(err, BackupError::Checksum { .. }));
    assert_eq!(
        bad.state.lock().unwrap().writes.last().unwrap().1,
        vec![0, 0]
    );
}

// ---------- Recipe (JPEG + RAF) & EXIF tests ----------

fn build_test_jpeg_with_makernote(entries: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut note = b"FUJIFILM".to_vec();
    note.extend_from_slice(&12u32.to_le_bytes());
    note.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, typ, val) in entries {
        let size = match typ {
            3 => 2usize,
            4 | 9 => 4,
            _ => 1,
        };
        note.extend_from_slice(&tag.to_le_bytes());
        note.extend_from_slice(&typ.to_le_bytes());
        note.extend_from_slice(&((val.len() / size) as u32).to_le_bytes());
        let mut padded = val.clone();
        padded.resize(4, 0);
        note.extend_from_slice(&padded[..4]);
    }
    note.extend_from_slice(&0u32.to_le_bytes());

    let exif_ifd = 8 + 2 + 12 + 4;
    let note_at = exif_ifd + 2 + 12 + 4;
    let mut tiff = vec![0x49, 0x49, 0x2a, 0x00];
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x8769u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&(exif_ifd as u32).to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());

    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x927cu16.to_le_bytes());
    tiff.extend_from_slice(&7u16.to_le_bytes());
    tiff.extend_from_slice(&(note.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&(note_at as u32).to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&note);

    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let len = (app1.len() + 2) as u16;
    let mut jpg = vec![0xff, 0xd8, 0xff, 0xe1, (len >> 8) as u8, (len & 0xff) as u8];
    jpg.extend_from_slice(&app1);
    jpg.extend_from_slice(&[0xff, 0xd9]);
    jpg
}

#[test]
fn recipe_reads_from_both_jpeg_and_raf_plus_exif_and_battery() {
    let s32 = |v: i32| v.to_le_bytes().to_vec();
    let jpg = build_test_jpeg_with_makernote(&[
        (0x1001, 3, vec![0x02, 0]),
        (0x1002, 3, vec![0, 0]),
        (0x1003, 3, vec![0x00, 0x01]),
        (0x100e, 3, vec![0xe0, 0x02]),
        (0x1040, 9, s32(16)),
        (0x1041, 9, s32(16)),
        (0x1047, 9, s32(32)),
        (0x1048, 9, s32(64)),
        (0x104c, 3, vec![16, 0]),
        (0x104e, 9, s32(32)),
        (0x1401, 3, vec![0x00, 0x06]),
        (0x1402, 3, vec![1, 0]),
        (0x1403, 3, vec![0x90, 0x01]),
    ]);

    let (recipe, _) = RecipeReader::read_bytes(&jpg);
    let r = recipe.expect("recipe from JPEG");
    assert_eq!(r.film, "Classic Chrome");
    assert_eq!(r.dynamic_range.as_deref(), Some("DR400"));
    assert_eq!(r.highlight.as_deref(), Some("−1"));
    assert_eq!(r.shadow.as_deref(), Some("−1"));
    assert_eq!(r.color.as_deref(), Some("+2"));
    assert_eq!(r.sharpness.as_deref(), Some("−2"));
    assert_eq!(r.noise_reduction.as_deref(), Some("−4"));
    assert_eq!(r.grain.as_deref(), Some("Weak Small"));
    assert_eq!(r.color_chrome.as_deref(), Some("Strong"));
    assert_eq!(r.color_chrome_blue.as_deref(), Some("Weak"));
    assert_eq!(r.white_balance.as_deref(), Some("Auto"));

    // Same MakerNote embedded inside a Fujifilm .RAF container
    let raf = raf_shaped(4096, Some(&jpg));
    let (raf_recipe, _) = RecipeReader::read_bytes(&raf);
    assert_eq!(raf_recipe.as_ref(), Some(&r));

    // EXIF orientation
    let mut head = vec![0xff, 0xd8, 0xff, 0xe1, 0x00, 0x22];
    head.extend_from_slice(b"Exif\0\0");
    head.extend_from_slice(&[0x49, 0x49, 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00]);
    head.extend_from_slice(&[
        0x01, 0x00, 0x12, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00,
    ]);
    head.extend_from_slice(&[0, 0, 0, 0]);
    assert_eq!(Exif::orientation(&head), Some(8));

    // Battery fractions
    assert_eq!(battery_fraction(Some(11), None), Some(1.0));
    assert_eq!(battery_fraction(Some(8), Some(3)), Some(0.4));
    assert_eq!(battery_fraction(None, Some(3)), Some(1.0));
    assert_eq!(battery_fraction(None, None), None);
}

// ---------- Real TCP Loopback tests ----------

#[tokio::test]
async fn real_tcp_loopback_with_stall_reconnect_and_diagnostics() {
    let frames = vec![
        CardFrame {
            handle: 4,
            name: "DSCF4436.JPG".into(),
            bytes: 2_500_000,
            recipe: String::new(),
        },
        CardFrame {
            handle: 9,
            name: "DSCF4490.JPG".into(),
            bytes: 700_000,
            recipe: String::new(),
        },
    ];
    let faults = Faults {
        flaky_handshake: true,
        require_ok: false,
        stall_chunk: true,
        lie_about_size: true,
        impatient_open: false,
    };
    let control = RunControl::new(true);
    let body = VirtualBody::new(faults, control.clone(), frames.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(Mutex::new(0usize));

    let body_srv = body.clone();
    let acc_srv = accepted.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let _ = sock.set_nodelay(true);
            *acc_srv.lock().unwrap() += 1;
            body_srv.note_connect();
            let b = body_srv.clone();
            tokio::spawn(async move {
                let mut silent = false;
                loop {
                    let mut len_buf = [0u8; 4];
                    if sock.read_exact(&mut len_buf).await.is_err() {
                        break;
                    }
                    let len = u32::from_le_bytes(len_buf) as usize;
                    if len < 4 {
                        break;
                    }
                    let mut pkt = vec![0u8; len];
                    pkt[..4].copy_from_slice(&len_buf);
                    if sock.read_exact(&mut pkt[4..]).await.is_err() {
                        break;
                    }
                    if silent {
                        continue;
                    }
                    match b.handle(&pkt) {
                        fuji_core::Reply::Silent => {}
                        fuji_core::Reply::Bytes(bytes) => {
                            if sock.write_all(&bytes).await.is_err() {
                                break;
                            }
                        }
                        fuji_core::Reply::Stall(bytes) => {
                            let _ = sock.write_all(&bytes).await;
                            silent = true;
                        }
                    }
                }
            });
        }
    });

    let dir = TempDir::new().unwrap();
    let diag_dir = TempDir::new().unwrap();
    let log = Arc::new(SessionLog::new(Some(diag_dir.path()), "loopback"));
    let log_cb = log.clone();
    let link: Arc<dyn ByteLink> = Arc::new(
        TcpLink::new("127.0.0.1", port)
            .with_timeouts(Duration::from_secs(2), Duration::from_secs(1)),
    );
    let res = Importer::run(
        link,
        RunOptions {
            live: true,
            save_directory: Some(dir.path().to_path_buf()),
            host: "127.0.0.1".into(),
            faults,
            control,
            ..Default::default()
        },
        Arc::new(move |l| log_cb.append(l)),
    )
    .await;
    server.abort();
    log.close();

    assert!(res.ok, "{}", res.summary);
    assert_eq!(res.files.iter().map(|f| f.state.as_str()).collect::<Vec<_>>(), vec!["full", "full"]);
    assert_eq!(*accepted.lock().unwrap(), 2);
    for frame in &frames {
        assert_eq!(
            fs::metadata(dir.path().join(&frame.name)).unwrap().len() as usize,
            frame.bytes
        );
    }

    let report = Diagnostics::build(
        &log,
        "Wi-Fi",
        "127.0.0.1",
        DeviceInfo::current("test", "loopback"),
        res,
    );
    assert!(report.findings.iter().any(|f| f.title.contains("stall")));
    assert!(report.findings.iter().any(|f| f.title.contains("Init Fail")));
    let txt = Diagnostics::text(&report);
    assert!(txt.contains("PHASES"));
    assert!(txt.contains("DSCF4436.JPG"));
    let (txt_path, json_path) = Diagnostics::save(diag_dir.path(), &report).unwrap();
    assert!(txt_path.exists());
    assert!(json_path.exists());
}
