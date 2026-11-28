use std::collections::HashSet;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::bytes::{
    ByteFormat, CardFrame, DeviceDescription, Exif, Fuji, FujiArray, FujiEvents, ObjectInfo,
    Packets, PtpString, le,
};
use crate::link::{ByteLink, LinkError, WindowStats};
use crate::pairs::ImportFormat;
use crate::part::{FileCheck, PartFile};
use crate::virtual_body::{Faults, RunControl, VirtualBody, VirtualLink};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Bridge,
    XApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Wifi,
    Usb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSize {
    #[default]
    Original,
    Small,
    ExtraSmall,
}

impl ImportSize {
    pub fn rate(self) -> Option<u16> {
        match self {
            Self::Original => None,
            Self::Small => Some(1),
            Self::ExtraSmall => Some(0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Small => "Resized S",
            Self::ExtraSmall => "Resized XS",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraceLine {
    pub id: usize,
    pub ms: f64,
    pub dir: String,
    pub title: String,
    pub detail: String,
    pub hex: String,
    pub level: String,
    pub op: String,
    pub took: Option<f64>,
    pub bytes: usize,
    pub file: String,
    pub first_byte: Option<f64>,
    pub gap: Option<f64>,
    pub receives: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileResult {
    pub handle: u32,
    pub name: String,
    pub got: usize,
    pub total: usize,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResult {
    pub ok: bool,
    pub reason: String,
    pub summary: String,
    pub files: Vec<FileResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareRow {
    pub id: String,
    pub fault: String,
    pub xapp: String,
    pub bridge: String,
    pub xapp_ok: bool,
    pub bridge_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveProgress {
    pub index: usize,
    pub count: usize,
    pub name: String,
    pub got: usize,
    pub total: usize,
    pub bytes_per_second: f64,
    pub copied_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardPhoto {
    pub handle: u32,
    pub name: String,
    pub bytes: usize,
    pub captured: Option<String>,
    pub thumb: Vec<u8>,
    pub orientation: u16,
}

pub type LogCallback = Arc<dyn Fn(TraceLine) + Send + Sync>;
pub type PreviewCallback = Arc<dyn Fn(CardPhoto) + Send + Sync>;
pub type ProgressCallback = Arc<dyn Fn(LiveProgress) + Send + Sync>;
pub type CardCountCallback = Arc<dyn Fn(usize) + Send + Sync>;
pub type SessionUpCallback = Arc<dyn Fn() + Send + Sync>;
pub type RejoinCallback =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

pub struct RunOptions {
    pub kind: ClientKind,
    pub frames: Vec<CardFrame>,
    pub faults: Faults,
    pub control: Arc<RunControl>,
    pub probe_ok: bool,
    pub pace_nanos: u64,
    pub live: bool,
    pub save_directory: Option<PathBuf>,
    pub skip_existing: bool,
    pub host: String,
    pub transport: Transport,
    pub latest: Option<usize>,
    pub skip_newest: usize,
    pub card_count: Option<CardCountCallback>,
    pub only: Option<HashSet<u32>>,
    pub preview: Option<PreviewCallback>,
    pub progress: Option<ProgressCallback>,
    pub clock_origin: Option<Instant>,
    pub delete: bool,
    pub transfer_timeout: Option<Duration>,
    pub size: ImportSize,
    pub format: ImportFormat,
    pub window: usize,
    pub rejoin: Option<RejoinCallback>,
    pub benchmark: Option<Vec<usize>>,
    pub session_up: Option<SessionUpCallback>,
    pub keep_open: bool,
    pub reuse: Option<LiveSession>,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            kind: ClientKind::Bridge,
            frames: Vec::new(),
            faults: Faults::NONE,
            control: RunControl::new(true),
            probe_ok: false,
            pace_nanos: 0,
            live: false,
            save_directory: None,
            skip_existing: true,
            host: Fuji::CAMERA_HOST.into(),
            transport: Transport::Wifi,
            latest: None,
            skip_newest: 0,
            card_count: None,
            only: None,
            preview: None,
            progress: None,
            clock_origin: None,
            delete: false,
            transfer_timeout: None,
            size: ImportSize::Original,
            format: ImportFormat::JpgAndRaw,
            window: Fuji::PARTIAL_MAX,
            rejoin: None,
            benchmark: None,
            session_up: None,
            keep_open: false,
            reuse: None,
        }
    }
}

/// XApp battery mapping: D242 `6..=11` (five-bar), standard `5001` `1..=3` (three-bar).
pub fn battery_fraction(multi: Option<u32>, level: Option<u32>) -> Option<f64> {
    if let Some(m) = multi
        && (6..=11).contains(&m)
    {
        const STEPS: [f64; 6] = [0.1, 0.2, 0.4, 0.6, 0.8, 1.0];
        return Some(STEPS[(m - 6) as usize]);
    }
    if let Some(l) = level
        && (1..=3).contains(&l)
    {
        return Some(l as f64 / 3.0);
    }
    None
}

pub struct LiveSession {
    pub link: Arc<dyn ByteLink>,
    io: Arc<SessionIo>,
    pub host: String,
    pub since: Instant,
}

impl LiveSession {
    pub fn battery(&self) -> Option<f64> {
        self.io.state.lock().unwrap().battery
    }
}

struct Exchange {
    payload: Vec<u8>,
    completed: bool,
    response: u16,
    error: Option<LinkError>,
}

struct SessionIo {
    link: Arc<dyn ByteLink>,
    state: Mutex<SessionIoState>,
}

struct SessionIoState {
    log: LogCallback,
    origin: Instant,
    keep_open: bool,
    tid: u32,
    object_count: usize,
    real_size_info: bool,
    resize_rate: Option<u16>,
    slow_info_only: bool,
    tried_thumb_fallback: bool,
    battery: Option<f64>,
    import_handles: Vec<u32>,
    transport: Transport,
    file: String,
    seq: usize,
    head_at: f64,
}

impl SessionIo {
    fn new(link: Arc<dyn ByteLink>, log: LogCallback, origin: Option<Instant>) -> Arc<Self> {
        Arc::new(Self {
            link,
            state: Mutex::new(SessionIoState {
                log,
                origin: origin.unwrap_or_else(Instant::now),
                keep_open: false,
                tid: 1,
                object_count: 0,
                real_size_info: false,
                resize_rate: None,
                slow_info_only: false,
                tried_thumb_fallback: false,
                battery: None,
                import_handles: Vec::new(),
                transport: Transport::Wifi,
                file: String::new(),
                seq: 1,
                head_at: 0.0,
            }),
        })
    }

    fn rebind(&self, log: LogCallback, origin: Option<Instant>) {
        let mut st = self.state.lock().unwrap();
        st.log = log;
        st.origin = origin.unwrap_or_else(Instant::now);
    }

    fn now(&self) -> f64 {
        self.state
            .lock()
            .unwrap()
            .origin
            .elapsed()
            .as_secs_f64()
            * 1000.0
    }

    fn force_compression(&self) -> u16 {
        if self.state.lock().unwrap().resize_rate.is_none() {
            2
        } else {
            1
        }
    }

    async fn finish(&self) {
        let keep = self.state.lock().unwrap().keep_open;
        if !keep {
            self.link.close().await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit(
        &self,
        dir: &str,
        title: &str,
        detail: &str,
        data: &[u8],
        level: &str,
        op: &str,
        took: Option<f64>,
        bytes: usize,
        first_byte: Option<f64>,
        stats: Option<WindowStats>,
    ) {
        let (cb, line) = {
            let mut st = self.state.lock().unwrap();
            let ms = st.origin.elapsed().as_secs_f64() * 1000.0;
            let id = st.seq;
            st.seq += 1;
            let line = TraceLine {
                id,
                ms,
                dir: dir.into(),
                title: title.into(),
                detail: detail.into(),
                hex: if data.is_empty() {
                    String::new()
                } else {
                    Packets::hex(data, 24)
                },
                level: level.into(),
                op: op.into(),
                took,
                bytes,
                file: st.file.clone(),
                first_byte,
                gap: stats.map(|s| s.longest_gap_ms),
                receives: stats.map(|s| s.receives),
            };
            (st.log.clone(), line)
        };
        cb(line);
    }

    fn note(&self, title: &str, detail: &str, op: &str, took: Option<f64>, bytes: usize, data: &[u8]) {
        self.emit("...", title, detail, data, "info", op, took, bytes, None, None);
    }

    fn out(&self, title: &str, detail: &str, data: &[u8], op: &str) {
        self.emit("OUT", title, detail, data, "info", op, None, 0, None, None);
    }

    fn ok(&self, title: &str, detail: &str, op: &str, took: Option<f64>, bytes: usize) {
        self.emit("IN", title, detail, &[], "ok", op, took, bytes, None, None);
    }

    fn wait(&self, title: &str, detail: &str, op: &str) {
        self.emit("IN", title, detail, &[], "wait", op, None, 0, None, None);
    }

    fn fail(&self, title: &str, detail: &str, op: &str, took: Option<f64>, bytes: usize) {
        self.emit("ERR", title, detail, &[], "fail", op, took, bytes, None, None);
    }

    async fn read_packet(&self) -> Result<Vec<u8>, LinkError> {
        let head = self.link.read_exact(4).await?;
        let now = self.now();
        self.state.lock().unwrap().head_at = now;
        let len = le::u32_at(&head, 0) as usize;
        if !(4..=Fuji::WINDOW_MAX + 65_536).contains(&len) {
            return Err(LinkError::BadLength(len));
        }
        if len == 4 {
            return Ok(head);
        }
        let rest = self.link.read_exact(len - 4).await?;
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&head);
        out.extend_from_slice(&rest);
        Ok(out)
    }

    fn accept(packet: &[u8]) -> Result<(), LinkError> {
        if Packets::ptp_type(packet) != 3 {
            return Ok(());
        }
        let rc = Packets::ptp_code(packet);
        if !Fuji::okay(rc) {
            return Err(LinkError::Response(rc));
        }
        Ok(())
    }

    fn answered(&self, title: &str, response: &[u8], op: &str, start: f64, bytes: usize) {
        let rc = if Packets::ptp_type(response) == 3 {
            Packets::ptp_code(response)
        } else {
            0
        };
        let detail = if rc == 0 {
            "No response code.".into()
        } else if bytes > 0 {
            format!("0x{rc:04x}, {}", ByteFormat::string(bytes))
        } else {
            format!("0x{rc:04x}")
        };
        self.emit(
            "IN",
            title,
            &detail,
            &[],
            "ok",
            op,
            Some(self.now() - start),
            bytes,
            None,
            None,
        );
    }

    async fn command(
        &self,
        code: u16,
        tid: u32,
        params: &[u32],
        title: &str,
        op: &str,
    ) -> Result<Vec<u8>, LinkError> {
        let packet = Packets::command(code, tid, params);
        self.out(title, &Packets::hex(&packet, 24), &packet, op);
        let start = self.now();
        let res: Result<Vec<u8>, LinkError> = async {
            self.link.write(&packet).await?;
            let first = self.read_packet().await?;
            let mut payload = Vec::new();
            let last = if Packets::ptp_type(&first) == 2 {
                payload = Packets::payload(&first).to_vec();
                self.read_packet().await?
            } else {
                first
            };
            Self::accept(&last)?;
            self.answered(title, &last, op, start, payload.len());
            Ok(payload)
        }
        .await;
        if let Err(ref e) = res {
            self.fail(title, &e.to_string(), op, Some(self.now() - start), 0);
        }
        res
    }

    fn next_tid(&self) -> u32 {
        let mut st = self.state.lock().unwrap();
        let t = st.tid;
        st.tid += 1;
        t
    }

    async fn get_prop(&self, prop: u32, title: &str, op: &str) -> Result<Vec<u8>, LinkError> {
        let tid = self.next_tid();
        self.command(Fuji::GET_PROP, tid, &[prop], title, op).await
    }

    async fn set_prop(&self, prop: u32, value: &[u8], title: &str, op: &str) -> Result<(), LinkError> {
        let tid = self.next_tid();
        let mut packet = Packets::command(Fuji::SET_PROP, tid, &[prop]);
        let phase = Packets::data_phase(Fuji::SET_PROP, tid, value);
        self.out(title, &Packets::hex(value, 24), &packet, op);
        packet.extend_from_slice(&phase);
        let start = self.now();
        let res: Result<(), LinkError> = async {
            self.link.write(&packet).await?;
            let resp = self.read_packet().await?;
            Self::accept(&resp)?;
            self.answered(title, &resp, op, start, 0);
            Ok(())
        }
        .await;
        if let Err(ref e) = res {
            self.fail(title, &e.to_string(), op, Some(self.now() - start), 0);
        }
        res
    }

    async fn get_data(
        &self,
        code: u16,
        params: &[u32],
        title: &str,
        op: &str,
    ) -> Result<Vec<u8>, LinkError> {
        let tid = self.next_tid();
        self.command(code, tid, params, title, op).await
    }

    async fn object_size(&self, handle: u32, prop: u32) -> Option<usize> {
        let label = if prop == Fuji::OBJECT_SIZE {
            "ObjectSize".into()
        } else {
            format!("Object prop 0x{prop:04X}")
        };
        let data = self
            .get_data(
                Fuji::GET_OBJECT_PROP_VALUE,
                &[handle, prop],
                &format!("{label} #{handle}"),
                "info",
            )
            .await
            .ok()?;
        if data.len() >= 8 {
            let lo = le::u32_at(&data, 0) as u64;
            let hi = le::u32_at(&data, 4) as u64;
            Some((lo | (hi << 32)) as usize)
        } else if data.len() >= 4 {
            Some(le::u32_at(&data, 0) as usize)
        } else {
            None
        }
    }

    async fn quick_description(&self, handle: u32, with_date: bool) -> Option<(String, usize, Option<String>)> {
        let size = self.object_size(handle, Fuji::OBJECT_SIZE).await?;
        if size == 0 {
            return None;
        }
        let raw_name = self
            .get_data(
                Fuji::GET_OBJECT_PROP_VALUE,
                &[handle, Fuji::OBJECT_FILE_NAME],
                &format!("ObjectFileName #{handle}"),
                "info",
            )
            .await
            .ok()?;
        let decoded = PtpString::decode(&raw_name)?;
        let base = Path::new(&decoded)
            .file_name()
            .and_then(|s| s.to_str())?
            .to_string();
        if base.is_empty() || base == "." || base == ".." {
            return None;
        }
        let mut date = None;
        if with_date
            && let Ok(raw_date) = self
                .get_data(
                    Fuji::GET_OBJECT_PROP_VALUE,
                    &[handle, Fuji::DATE_CREATED],
                    &format!("DateCreated #{handle}"),
                    "info",
                )
                .await
            && let Some(text) = PtpString::decode(&raw_date)
            && text.len() >= 15
            && text.as_bytes()[0].is_ascii_digit()
        {
            date = Some(text);
        }
        Some((base, size, date))
    }

    async fn camera_state(&self) -> Result<u32, LinkError> {
        let data = self.get_prop(Fuji::EVENTS, "Get 0xD212", "ok-wait").await?;
        let mut st = self.state.lock().unwrap();
        if let Some(count) = FujiEvents::value(&data, Fuji::OBJECT_COUNT) {
            st.object_count = count as usize;
        }
        if let Some(level) = battery_fraction(
            FujiEvents::value(&data, Fuji::BATTERY_MULTI),
            FujiEvents::value(&data, Fuji::BATTERY_LEVEL),
        ) {
            st.battery = Some(level);
        }
        Ok(FujiEvents::value(&data, Fuji::CAMERA_STATE).unwrap_or(0))
    }

    async fn finish_init(&self, name: &str) -> Result<bool, LinkError> {
        let packet = Packets::init_command(name);
        self.out(&format!("Init \"{name}\""), "Reconnect.", &packet, "reconnect");
        let start = self.now();
        self.link.write(&packet).await?;
        let reply = self.read_packet().await?;
        if reply.len() >= 8 && le::u32_at(&reply, 4) == 5 {
            self.fail(
                "Init Fail",
                "Retrying the reconnect.",
                "reconnect",
                Some(self.now() - start),
                0,
            );
            self.link.write(&packet).await?;
            let again = self.read_packet().await?;
            if again.len() >= 8 && le::u32_at(&again, 4) == 5 {
                self.fail(
                    "Init Fail",
                    "The new socket rejected the init twice.",
                    "reconnect",
                    Some(self.now() - start),
                    0,
                );
                return Ok(false);
            }
        }
        self.ok(
            "Init Ack",
            "Command socket is back.",
            "reconnect",
            Some(self.now() - start),
            0,
        );
        Ok(true)
    }

    async fn reopen(&self, settle: bool) -> Result<(), LinkError> {
        let start = self.now();
        self.link.open().await?;
        let transport = self.state.lock().unwrap().transport;
        if transport == Transport::Usb {
            self.ok(
                "USB connected",
                "Reconnect.",
                "reconnect",
                Some(self.now() - start),
                0,
            );
            self.state.lock().unwrap().tid += 1;
            return Ok(());
        }
        self.ok(
            "TCP connected",
            "Reconnect.",
            "reconnect",
            Some(self.now() - start),
            0,
        );
        if !self.finish_init("Fuji Bridge").await? {
            return Err(LinkError::Rejected);
        }
        let settle_start = self.now();
        if settle {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.note(
            "Settle 50 ms",
            "OpenSession inside this window gets silence, not an error code.",
            "settle",
            Some(self.now() - settle_start),
            0,
            &[],
        );
        self.state.lock().unwrap().tid = 1;
        let _ = self
            .command(Fuji::OPEN_SESSION, 1, &[1], "OpenSession", "reconnect")
            .await?;
        self.state.lock().unwrap().tid = 2;
        self.set_prop(
            Fuji::CLIENT_STATE,
            &le::data16(20),
            "Set DF01 = 20",
            "reconnect",
        )
        .await?;
        let (resize_rate, force_comp, real_size) = {
            let st = self.state.lock().unwrap();
            (
                st.resize_rate,
                if st.resize_rate.is_none() { 2 } else { 1 },
                st.real_size_info,
            )
        };
        if let Some(rate) = resize_rate {
            self.set_prop(
                Fuji::RESIZE_RATE,
                &le::data16(rate),
                &format!("Set D22E = {rate}"),
                "reconnect",
            )
            .await?;
        }
        self.set_prop(
            Fuji::COMPRESS_SMALL,
            &le::data16(force_comp),
            &format!("Set D226 = {force_comp}"),
            "reconnect",
        )
        .await?;
        if real_size {
            self.set_prop(
                Fuji::CORRECT_SIZE,
                &le::data16(1),
                "Set D227 = 1",
                "reconnect",
            )
            .await?;
        }
        Ok(())
    }

    async fn partial(&self, handle: u32, offset: usize, ask: usize, name: &str, op: &str) -> Exchange {
        let tid = self.next_tid();
        let packet = Packets::command(Fuji::GET_PARTIAL, tid, &[handle, offset as u32, ask as u32]);
        self.out(
            &format!("GetPartialObject {name}"),
            &format!("Offset {offset}, max {ask}."),
            &packet,
            op,
        );
        let start = self.now();
        let mut payload = Vec::new();
        let transport = self.state.lock().unwrap().transport;
        let res: Result<Exchange, LinkError> = async {
            self.link.write(&packet).await?;
            self.link.mark_window();
            let first = self.read_packet().await?;
            let head_at = self.state.lock().unwrap().head_at;
            let first_byte = if transport == Transport::Usb {
                None
            } else {
                Some(head_at - start)
            };
            if Packets::ptp_type(&first) == 3 {
                let rc = Packets::ptp_code(&first);
                self.emit(
                    "IN",
                    &format!("Partial {name}"),
                    &format!("No data phase, response 0x{rc:04x}."),
                    &[],
                    "fail",
                    op,
                    Some(self.now() - start),
                    0,
                    None,
                    None,
                );
                return Ok(Exchange {
                    payload: Vec::new(),
                    completed: true,
                    response: rc,
                    error: None,
                });
            }
            payload.extend_from_slice(Packets::payload(&first));
            let data_done = self.now();
            let response = self.read_packet().await?;
            let rc = if Packets::ptp_type(&response) == 3 {
                Packets::ptp_code(&response)
            } else {
                0
            };
            let took = self.now() - start;
            let stats = self.link.window_stats();
            let flow = stats
                .map(|s| {
                    format!(
                        ", {} receives, longest silence {:.0} ms",
                        s.receives, s.longest_gap_ms
                    )
                })
                .unwrap_or_default();
            self.emit(
                "IN",
                &format!("Partial {name}"),
                &format!(
                    "{} at {offset} in {:.0} ms, {}. First byte {}, response {:.0} ms after data{flow}.",
                    ByteFormat::string(payload.len()),
                    took,
                    ByteFormat::rate(payload.len() as f64, took),
                    first_byte
                        .map(|v| format!("{v:.0} ms"))
                        .unwrap_or_else(|| "n/a".into()),
                    self.now() - data_done
                ),
                &[],
                if Fuji::okay(rc) { "ok" } else { "fail" },
                op,
                Some(took),
                payload.len(),
                first_byte,
                stats,
            );
            Ok(Exchange {
                payload: std::mem::take(&mut payload),
                completed: true,
                response: rc,
                error: None,
            })
        }
        .await;

        match res {
            Ok(ex) => ex,
            Err(err) => {
                let stats = self.link.window_stats();
                self.emit(
                    "ERR",
                    &format!("Partial {name}"),
                    &format!(
                        "{err}. {} kept from this window.",
                        ByteFormat::string(payload.len())
                    ),
                    &[],
                    "fail",
                    op,
                    Some(self.now() - start),
                    payload.len(),
                    None,
                    stats,
                );
                Exchange {
                    payload,
                    completed: false,
                    response: 0,
                    error: Some(err),
                }
            }
        }
    }
}

pub struct Importer;

impl Importer {
    pub async fn run(link: Arc<dyn ByteLink>, options: RunOptions, log: LogCallback) -> RunResult {
        Self::session(link, options, log).await.0
    }

    pub async fn session(
        link: Arc<dyn ByteLink>,
        mut options: RunOptions,
        log: LogCallback,
    ) -> (RunResult, Option<LiveSession>) {
        let reuse = options.reuse.take();
        let reused = reuse.is_some();
        let io = if let Some(live) = reuse {
            live.io.rebind(log, options.clock_origin);
            live.io
        } else {
            SessionIo::new(link.clone(), log, options.clock_origin)
        };
        {
            let mut st = io.state.lock().unwrap();
            st.keep_open = options.keep_open;
            st.resize_rate = None;
            st.real_size_info = false;
            st.file.clear();
        }

        let result = Self::perform(link.clone(), &options, &io, reused).await;
        if !options.keep_open {
            return (result, None);
        }
        if result.ok && result.reason != "still-waiting" {
            io.note(
                "Session kept",
                "The Wi-Fi session stays open for the next action.",
                "done",
                None,
                0,
                &[],
            );
            return (
                result,
                Some(LiveSession {
                    link,
                    io,
                    host: options.host,
                    since: Instant::now(),
                }),
            );
        }
        link.close().await;
        (result, None)
    }

    pub async fn probe(live: &LiveSession) -> bool {
        live.link.set_read_timeout(Duration::from_secs(4));
        let ok = live.io.camera_state().await.is_ok();
        live.link.set_read_timeout(Duration::from_secs(30));
        if !ok {
            live.link.close().await;
        }
        ok
    }

    pub fn misalignment(offset: usize, total: usize) -> usize {
        if offset >= total { 0 } else { offset % 512 }
    }

    pub fn delete_refusal(rc: u16) -> String {
        match rc {
            Fuji::OBJECT_WRITE_PROTECTED => "the photo is protected".into(),
            Fuji::STORE_READ_ONLY | Fuji::PARTIAL_DELETION => {
                "the card is locked or read-only".into()
            }
            Fuji::OPERATION_NOT_SUPPORTED => "this connection mode does not allow deleting".into(),
            Fuji::INVALID_OBJECT => "the photo is no longer on the card".into(),
            other => format!("response 0x{other:04X}"),
        }
    }

    async fn perform(
        link: Arc<dyn ByteLink>,
        options: &RunOptions,
        io: &Arc<SessionIo>,
        reused: bool,
    ) -> RunResult {
        io.state.lock().unwrap().transport = options.transport;
        let usb = options.transport == Transport::Usb;
        let wire = if usb {
            "USB".to_string()
        } else {
            format!("TCP {}:{}", options.host, Fuji::PORT)
        };
        let files: Vec<FileResult> = options
            .frames
            .iter()
            .map(|f| FileResult {
                handle: f.handle,
                name: f.name.clone(),
                got: 0,
                total: f.bytes,
                state: "lost".into(),
            })
            .collect();
        if options.frames.is_empty() && !options.live {
            return RunResult {
                ok: false,
                reason: "empty".into(),
                summary: "Nothing selected on the card.".into(),
                files,
            };
        }
        if options.control.is_aborted() {
            return Self::stop(files, io).await;
        }

        let io_net = io.clone();
        link.observe(Arc::new(move |title, detail| {
            io_net.note(title, detail, "net", None, 0, &[]);
        }));

        if reused {
            io.ok(
                "Session reused",
                "Still open from the last action: no wake, no join, no handshake.",
                "connect",
                Some(0.0),
                0,
            );
            let refresh_start = io.now();
            let _ = io.camera_state().await;
            let _ = io.get_prop(Fuji::IMPORT_COUNT, "Get D620", "setup").await;
            if let Ok(handles) = io
                .get_prop(Fuji::IMPORT_HANDLES, "Get D621 handles", "setup")
                .await
            {
                io.state.lock().unwrap().import_handles = FujiArray::handles(&handles);
            }
            let (hc, oc) = {
                let st = io.state.lock().unwrap();
                (st.import_handles.len(), st.object_count)
            };
            io.ok(
                "Card list refreshed",
                &format!("{hc} handles in D621, D222 = {oc}."),
                "setup-total",
                Some(io.now() - refresh_start),
                0,
            );
            return Self::after_handshake(link, options, io, files).await;
        }

        let connect_start = io.now();
        if let Err(err) = link.open().await {
            io.fail(
                if usb {
                    "USB open failed"
                } else {
                    "TCP connect failed"
                },
                &format!("{wire}. {err}"),
                "connect",
                Some(io.now() - connect_start),
                0,
            );
            return RunResult {
                ok: false,
                reason: "link".into(),
                summary: if usb {
                    format!("No camera on USB. {err}")
                } else {
                    format!("Could not open TCP {}. {err}", Fuji::PORT)
                },
                files,
            };
        }
        io.ok(
            if usb { "USB connected" } else { "TCP connected" },
            &format!("{wire}."),
            "connect",
            Some(io.now() - connect_start),
            0,
        );

        if usb {
            if let Err(err) = Self::usb_listing(io).await {
                link.close().await;
                return RunResult {
                    ok: false,
                    reason: "link".into(),
                    summary: format!("Could not list the card over USB. {err}"),
                    files,
                };
            }
        } else {
            if let Some(early) = Self::wifi_handshake(io, &link, options, files.clone()).await {
                return early;
            }
            if options.live {
                let multi = io
                    .get_prop(Fuji::BATTERY_MULTI, "Get 0xD242", "setup")
                    .await
                    .ok()
                    .and_then(|d| (d.len() >= 2).then(|| le::u16_at(&d, 0) as u32));
                let level = io
                    .get_prop(Fuji::BATTERY_LEVEL, "Get 0x5001", "setup")
                    .await
                    .ok()
                    .and_then(|d| {
                        if d.len() >= 2 {
                            Some(le::u16_at(&d, 0) as u32)
                        } else {
                            d.first().map(|&b| b as u32)
                        }
                    });
                if let Some(frac) = battery_fraction(multi, level) {
                    io.state.lock().unwrap().battery = Some(frac);
                }
                let bat_str = io
                    .state
                    .lock()
                    .unwrap()
                    .battery
                    .map(|b| format!(", {:.0}%", b * 100.0))
                    .unwrap_or_default();
                io.note(
                    "Camera battery",
                    &format!(
                        "D242 = {}, 5001 = {}{bat_str}.",
                        multi
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "none".into()),
                        level
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "none".into()),
                    ),
                    "setup",
                    None,
                    0,
                    &[],
                );
            }
            if let Some(cb) = &options.session_up {
                cb();
            }
        }

        Self::after_handshake(link, options, io, files).await
    }

    async fn usb_listing(io: &SessionIo) -> Result<(), LinkError> {
        let setup_start = io.now();
        if let Ok(info) = io
            .get_data(Fuji::GET_DEVICE_INFO, &[], "GetDeviceInfo", "setup")
            .await
        {
            let desc = DeviceDescription::parse(&info);
            if !desc.is_empty() {
                io.note("Body", &desc, "setup", None, 0, &[]);
            }
        }
        let list = io
            .get_data(
                Fuji::GET_OBJECT_HANDLES,
                &[0xffff_ffff, 0, 0],
                "GetObjectHandles",
                "setup",
            )
            .await?;
        let handles = FujiArray::handles(&list);
        let count = handles.len();
        io.state.lock().unwrap().import_handles = handles;
        io.ok(
            "Card listed",
            &format!("{count} objects, folders included."),
            "setup-total",
            Some(io.now() - setup_start),
            0,
        );
        Ok(())
    }

    async fn wifi_handshake(
        io: &SessionIo,
        link: &Arc<dyn ByteLink>,
        options: &RunOptions,
        files: Vec<FileResult>,
    ) -> Option<RunResult> {
        let kind = options.kind;
        let faults = options.faults;
        io.note(
            "Join the body",
            &format!("Command socket is TCP {}:{}.", options.host, Fuji::PORT),
            "",
            None,
            0,
            &[],
        );
        let name = if kind == ClientKind::Bridge {
            "Fuji Bridge"
        } else {
            "XApp"
        };
        let attempts = if kind == ClientKind::Bridge { 3 } else { 1 };
        let mut linked = false;

        for attempt in 0..attempts {
            if options.control.is_aborted() {
                return Some(Self::stop(files, io).await);
            }
            let packet = Packets::init_command(name);
            let title = if attempt == 0 {
                format!("Init \"{name}\"")
            } else {
                format!("Init retry {}", attempt + 1)
            };
            io.out(
                &title,
                "82 bytes, version 0x8f53e4f2 before the GUID.",
                &packet,
                "init",
            );
            let init_start = io.now();
            let _ = link.write(&packet).await;
            match io.read_packet().await {
                Ok(reply) => {
                    let typ = if reply.len() >= 8 {
                        le::u32_at(&reply, 4)
                    } else {
                        0
                    };
                    if typ == 5 {
                        io.fail(
                            "Init Fail",
                            if kind == ClientKind::Bridge {
                                "Type 5. Sending the init again."
                            } else {
                                "Type 5. XApp treats this as a dead session."
                            },
                            "init",
                            Some(io.now() - init_start),
                            0,
                        );
                        if kind == ClientKind::XApp {
                            link.close().await;
                            return Some(RunResult {
                                ok: false,
                                reason: "init-fail".into(),
                                summary: "XApp stopped on the first Init Fail. The body often does this once; send the init again.".into(),
                                files,
                            });
                        }
                        continue;
                    }
                    io.ok(
                        "Init Ack",
                        &format!("Type {typ}. Session is not open yet."),
                        "init",
                        Some(io.now() - init_start),
                        reply.len(),
                    );
                    linked = true;
                    break;
                }
                Err(err) => {
                    io.fail(
                        "Init read failed",
                        &err.to_string(),
                        "init",
                        Some(io.now() - init_start),
                        0,
                    );
                    link.close().await;
                    if kind == ClientKind::Bridge && options.live && attempt + 1 < attempts {
                        io.note(
                            "Reconnect",
                            "No answer to the init. Opening a new socket and sending it again.",
                            "reconnect",
                            None,
                            0,
                            &[],
                        );
                        if let Err(e) = link.open().await {
                            return Some(RunResult {
                                ok: false,
                                reason: "link".into(),
                                summary: format!("Reconnect failed. {e}"),
                                files,
                            });
                        }
                        continue;
                    }
                    return Some(RunResult {
                        ok: false,
                        reason: "link".into(),
                        summary: format!("Init read failed. {err}"),
                        files,
                    });
                }
            }
        }

        if !linked {
            link.close().await;
            return Some(RunResult {
                ok: false,
                reason: "init-fail".into(),
                summary: "Init never acknowledged.".into(),
                files,
            });
        }

        if kind == ClientKind::Bridge {
            let settle_start = io.now();
            if options.pace_nanos > 0 || options.live {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            io.note(
                "Settle 50 ms",
                "OpenSession inside this window gets silence, not an error code.",
                "settle",
                Some(io.now() - settle_start),
                0,
                &[],
            );
        } else if faults.impatient_open {
            io.fail(
                "OpenSession with no settle",
                "Sent inside the 50 ms window. The socket goes quiet.",
                "",
                None,
                0,
            );
            link.close().await;
            return Some(RunResult {
                ok: false,
                reason: "impatient".into(),
                summary: "XApp sent OpenSession before the body was listening.".into(),
                files,
            });
        }

        let open_tid = if kind == ClientKind::Bridge { 1 } else { 0 };
        if let Err(err) = io
            .command(Fuji::OPEN_SESSION, open_tid, &[1], "OpenSession", "open")
            .await
        {
            link.close().await;
            return Some(RunResult {
                ok: false,
                reason: "link".into(),
                summary: format!("OpenSession failed. {err}"),
                files,
            });
        }
        if kind == ClientKind::Bridge {
            io.state.lock().unwrap().tid = 2;
        }

        if faults.require_ok || options.live {
            let limit = if options.live {
                120
            } else if kind == ClientKind::XApp {
                8
            } else if options.probe_ok {
                3
            } else {
                240
            };
            let mut granted = (!faults.require_ok && !options.live) || options.control.is_ok();
            let wait_start = io.now();
            if !granted {
                for index in 0..limit {
                    if options.control.is_aborted() {
                        return Some(Self::stop(files, io).await);
                    }
                    let state = match io.camera_state().await {
                        Ok(s) => s,
                        Err(LinkError::Response(_)) => 0,
                        Err(err) => {
                            if options.live {
                                io.fail(
                                    "Event poll lost the socket",
                                    &err.to_string(),
                                    "ok-wait",
                                    Some(io.now() - wait_start),
                                    0,
                                );
                                link.close().await;
                                return Some(RunResult {
                                    ok: false,
                                    reason: "link".into(),
                                    summary: format!("The socket died while waiting for OK. {err}"),
                                    files,
                                });
                            }
                            0
                        }
                    };
                    io.wait(
                        &format!("DF00 = {state}"),
                        if index == 0 {
                            "EventsList 0xD212. 0 means the rear screen is still asking for OK."
                        } else {
                            "Still locked."
                        },
                        "ok-wait",
                    );
                    if state != 0 || options.control.is_ok() {
                        granted = true;
                        break;
                    }
                    if !options.probe_ok {
                        tokio::time::sleep(Duration::from_millis(if options.live {
                            400
                        } else {
                            350
                        }))
                        .await;
                    }
                }
            } else if options.live {
                let _ = io.camera_state().await;
            }

            if !granted {
                if kind == ClientKind::Bridge && options.probe_ok {
                    io.ok(
                        "Still polling for OK",
                        "Fuji Bridge does not give up here.",
                        "",
                        None,
                        0,
                    );
                    return Some(RunResult {
                        ok: true,
                        reason: "still-waiting".into(),
                        summary: "Fuji Bridge is still on the event poll. It has not dropped the session.".into(),
                        files,
                    });
                }
                io.fail(
                    "Gave up waiting for OK",
                    "Empty event lists, then the socket is closed.",
                    "ok-wait-total",
                    Some(io.now() - wait_start),
                    0,
                );
                link.close().await;
                return Some(RunResult {
                    ok: false,
                    reason: "ok-timeout".into(),
                    summary: "Stopped while the body was still on the OK screen. No photo was requested.".into(),
                    files,
                });
            }
            io.ok(
                "OK wait over",
                "Rear screen released the session.",
                "ok-wait-total",
                Some(io.now() - wait_start),
                0,
            );
        }

        io.ok(
            "DF00 = 2 FULL_ACCESS",
            if options.control.is_ok() {
                "OK landed."
            } else {
                "Unlocked."
            },
            "",
            None,
            0,
        );
        let setup_start = io.now();
        for (prop, label) in [
            (Fuji::OBJECT_VERSION, "DF22"),
            (Fuji::REMOTE_OBJECT_VERSION, "DF25"),
            (Fuji::IMAGE_GET_VERSION, "DF21"),
            (Fuji::REMOTE_VERSION, "DF24"),
        ] {
            let _ = io.get_prop(prop, &format!("Get {label}"), "setup").await;
        }
        let _ = io
            .set_prop(Fuji::CLIENT_STATE, &le::data16(20), "Set DF01 = 20", "setup")
            .await;
        Self::gallery(io).await;
        let (hc, oc) = {
            let st = io.state.lock().unwrap();
            (st.import_handles.len(), st.object_count)
        };
        io.ok(
            "Gallery ready",
            &format!(
                "{hc} handle{} in D621, D222 = {oc}.",
                if hc == 1 { "" } else { "s" }
            ),
            "setup-total",
            Some(io.now() - setup_start),
            0,
        );
        None
    }

    async fn gallery(io: &SessionIo) {
        if let Ok(view) = io.get_prop(Fuji::REMOTE_PHOTO_VIEW, "Get DF28", "setup").await {
            let _ = io
                .set_prop(Fuji::REMOTE_PHOTO_VIEW, &view, "Set DF28", "setup")
                .await;
        }
        let _ = io
            .set_prop(Fuji::COMPRESS_SMALL, &le::data16(0), "Set D226 = 0", "setup")
            .await;
        let _ = io
            .set_prop(Fuji::CORRECT_SIZE, &le::data16(0), "Set D227 = 0", "setup")
            .await;
        for (code, params, title) in [
            (
                Fuji::GET_EXTENSION_INFO,
                vec![0x1000_0001u32],
                "GetExtensionObjectInfo",
            ),
            (
                Fuji::GET_EXTENSION_THUMB,
                vec![0x1000_0001u32],
                "GetExtensionThumb",
            ),
            (Fuji::GET_FOLDERS, vec![], "GetImageImportFolders"),
        ] {
            let tid = io.next_tid();
            let _ = io.command(code, tid, &params, title, "setup").await;
        }
        let _ = io.get_prop(Fuji::UNKNOWN_D22B, "Get D22B", "setup").await;
        let tid = io.next_tid();
        let _ = io
            .command(Fuji::GET_DATES, tid, &[0, 30000], "GetImageImportDates", "setup")
            .await;
        let _ = io.get_prop(Fuji::IMPORT_COUNT, "Get D620", "setup").await;
        if let Ok(handles) = io
            .get_prop(Fuji::IMPORT_HANDLES, "Get D621 handles", "setup")
            .await
        {
            io.state.lock().unwrap().import_handles = FujiArray::handles(&handles);
        }
    }

    async fn after_handshake(
        link: Arc<dyn ByteLink>,
        options: &RunOptions,
        io: &Arc<SessionIo>,
        mut files: Vec<FileResult>,
    ) -> RunResult {
        let usb = options.transport == Transport::Usb;
        let mut queue = options.frames.clone();
        if options.live {
            let mut handles = {
                let st = io.state.lock().unwrap();
                if st.import_handles.is_empty() {
                    if st.object_count > 0 {
                        (1..=st.object_count as u32).collect()
                    } else {
                        Vec::new()
                    }
                } else {
                    st.import_handles.clone()
                }
            };
            if handles.is_empty() {
                link.close().await;
                return RunResult {
                    ok: false,
                    reason: "empty".into(),
                    summary: if usb {
                        "The card has no objects.".into()
                    } else {
                        "The body never listed import handles (D621) or an object count (D222).".into()
                    },
                    files,
                };
            }
            let mut ordered = handles.clone();
            ordered.sort_unstable();
            if ordered != handles
                && let (Some(&first), Some(&last)) = (handles.first(), handles.last())
            {
                io.note(
                    "Card order",
                    &format!(
                        "The body lists {first} … {last}. Sorted by handle: oldest {}, newest {}.",
                        ordered[0],
                        ordered[ordered.len() - 1]
                    ),
                    "setup",
                    None,
                    0,
                    &[],
                );
            }
            handles = ordered;
            if let Some(cb) = &options.card_count {
                cb(handles.len());
            }
            if let Some(only) = &options.only {
                handles.retain(|h| only.contains(h));
            } else {
                if options.skip_newest > 0 {
                    let remain = handles.len().saturating_sub(options.skip_newest);
                    io.note(
                        &format!("Skip newest {}", options.skip_newest),
                        &format!("Already listed. Continuing {remain} frames further back."),
                        "",
                        None,
                        0,
                        &[],
                    );
                    handles.truncate(remain);
                }
                if let Some(latest) = options.latest
                    && latest > 0
                    && handles.len() > latest
                {
                    io.note(
                        &format!("Newest {latest}"),
                        &format!(
                            "The card lists {}. Only the last {latest} are considered.",
                            handles.len()
                        ),
                        "",
                        None,
                        0,
                        &[],
                    );
                    let start = handles.len() - latest;
                    handles = handles[start..].to_vec();
                }
            }

            handles.reverse();
            queue = handles
                .into_iter()
                .map(|handle| {
                    options
                        .frames
                        .iter()
                        .find(|f| f.handle == handle)
                        .cloned()
                        .unwrap_or_else(|| CardFrame {
                            handle,
                            name: format!("DSCF{handle:04}.JPG"),
                            bytes: 0,
                            recipe: String::new(),
                        })
                })
                .collect();
            files = queue
                .iter()
                .map(|f| FileResult {
                    handle: f.handle,
                    name: f.name.clone(),
                    got: 0,
                    total: f.bytes,
                    state: "lost".into(),
                })
                .collect();
        }

        if options.delete {
            return Self::delete(&queue, files, io, &link, options).await;
        }
        Self::copy(&queue, files, io, &link, options).await
    }

    async fn delete(
        queue: &[CardFrame],
        mut files: Vec<FileResult>,
        io: &SessionIo,
        link: &Arc<dyn ByteLink>,
        options: &RunOptions,
    ) -> RunResult {
        let mut refusals = Vec::new();
        for (index, frame) in queue.iter().enumerate() {
            if options.control.is_aborted() {
                break;
            }
            let tid = io.next_tid();
            match io
                .command(
                    Fuji::DELETE_OBJECT,
                    tid,
                    &[frame.handle, 0],
                    &format!("DeleteObject {}", frame.name),
                    "delete",
                )
                .await
            {
                Ok(_) => files[index].state = "deleted".into(),
                Err(LinkError::Response(rc)) => {
                    files[index].state = "refused".into();
                    refusals.push(format!("{}: {}", frame.name, Self::delete_refusal(rc)));
                }
                Err(err) => {
                    link.close().await;
                    let done = files.iter().filter(|f| f.state == "deleted").count();
                    return RunResult {
                        ok: false,
                        reason: "link".into(),
                        summary: format!(
                            "Deleted {done} of {}, then the link failed. {err}",
                            queue.len()
                        ),
                        files,
                    };
                }
            }
        }
        io.finish().await;
        let done = files.iter().filter(|f| f.state == "deleted").count();
        if refusals.is_empty() {
            RunResult {
                ok: true,
                reason: "deleted".into(),
                summary: format!("Deleted {done} from the camera."),
                files,
            }
        } else {
            RunResult {
                ok: done > 0,
                reason: "delete-refused".into(),
                summary: format!(
                    "Deleted {done} of {}. The camera refused {}.",
                    queue.len(),
                    refusals.join("; ")
                ),
                files,
            }
        }
    }

    async fn reconnect(
        io: &SessionIo,
        link: &Arc<dyn ByteLink>,
        options: &RunOptions,
        resume: &str,
    ) -> Option<LinkError> {
        let pauses = [0u64, 1, 2, 4];
        let mut last = LinkError::Closed;
        for (attempt, pause) in pauses.iter().copied().enumerate() {
            if options.control.is_aborted() {
                return Some(LinkError::Closed);
            }
            if pause > 0 {
                if let Some(rejoin) = &options.rejoin {
                    let back = rejoin().await;
                    io.note(
                        "Wi-Fi check",
                        if back {
                            "This device is on the camera's network."
                        } else {
                            "This device is not on the camera's network, and joining it again did not work."
                        },
                        "reconnect",
                        None,
                        0,
                        &[],
                    );
                }
                tokio::time::sleep(Duration::from_secs(pause)).await;
            }
            let start = io.now();
            match io.reopen(options.pace_nanos > 0 || options.live).await {
                Ok(()) => {
                    let suffix = if attempt > 0 {
                        format!(" on attempt {}", attempt + 1)
                    } else {
                        String::new()
                    };
                    io.ok(
                        "Reconnected",
                        &format!("Resuming {resume}{suffix}."),
                        "reconnect-total",
                        Some(io.now() - start),
                        0,
                    );
                    return None;
                }
                Err(err) => {
                    last = err.clone();
                    io.fail(
                        "Reconnect failed",
                        &format!("Attempt {} of {}. {err}", attempt + 1, pauses.len()),
                        "reconnect-total",
                        Some(io.now() - start),
                        0,
                    );
                    link.close().await;
                }
            }
        }
        Some(last)
    }

    async fn bench(
        sizes: &[usize],
        queue: &[CardFrame],
        mut files: Vec<FileResult>,
        io: &SessionIo,
        link: &Arc<dyn ByteLink>,
        options: &RunOptions,
        fuji_props: bool,
    ) -> RunResult {
        let Some(frame) = queue.first() else {
            link.close().await;
            return RunResult {
                ok: false,
                reason: "empty".into(),
                summary: "No photo on the card to test with.".into(),
                files,
            };
        };
        io.state.lock().unwrap().file = frame.name.clone();
        let mut total = 0usize;
        if fuji_props
            && let Some(sz) = io.object_size(frame.handle, Fuji::OBJECT_SIZE).await
            && sz > 0
        {
            total = sz;
        }
        if total == 0
            && let Ok(info) = io
                .get_data(
                    Fuji::GET_OBJECT_INFO,
                    &[frame.handle],
                    &format!("GetObjectInfo #{}", frame.handle),
                    "prep",
                )
                .await
        {
            total = if options.transport == Transport::Usb {
                ObjectInfo::standard_size(&info)
            } else {
                ObjectInfo::compressed_size(&info)
            }
            .unwrap_or(0);
        }
        if total == 0 {
            link.close().await;
            return RunResult {
                ok: false,
                reason: "object-info".into(),
                summary: "The camera did not say how big its newest photo is.".into(),
                files,
            };
        }
        let span = total.min(8 * 1_048_576);
        let mut results = Vec::new();
        for (round, &size) in sizes.iter().enumerate() {
            if options.control.is_aborted() {
                return Self::stop(files, io).await;
            }
            let label = format!("{} windows", ByteFormat::string(size));
            if let Some(cb) = &options.progress {
                cb(LiveProgress {
                    index: round,
                    count: sizes.len(),
                    name: label.clone(),
                    got: 0,
                    total: span,
                    bytes_per_second: 0.0,
                    copied_bytes: 0,
                });
            }
            let mut offset = 0usize;
            let mut failed = false;
            let start = io.now();
            while offset < span {
                let ask = size.min(span - offset);
                let ex = io.partial(frame.handle, offset, ask, &label, "bench").await;
                if !ex.completed || !Fuji::okay(ex.response) || ex.payload.is_empty() {
                    failed = true;
                    if !ex.completed {
                        link.close().await;
                        if let Some(err) =
                            Self::reconnect(io, link, options, "the speed test").await
                        {
                            link.close().await;
                            return RunResult {
                                ok: false,
                                reason: "link".into(),
                                summary: format!("Reconnect failed during the speed test. {err}"),
                                files,
                            };
                        }
                    }
                    break;
                }
                offset += ex.payload.len();
                offset -= Self::misalignment(offset, total);
                let secs = ((io.now() - start) / 1000.0).max(0.001);
                if let Some(cb) = &options.progress {
                    cb(LiveProgress {
                        index: round,
                        count: sizes.len(),
                        name: label.clone(),
                        got: offset,
                        total: span,
                        bytes_per_second: offset as f64 / secs,
                        copied_bytes: offset,
                    });
                }
            }
            let took = io.now() - start;
            let rate = ByteFormat::rate(offset as f64, took);
            results.push(format!(
                "{}: {}",
                ByteFormat::string(size),
                if failed { "failed" } else { &rate }
            ));
            if failed {
                io.fail(
                    &format!("Window {}", ByteFormat::string(size)),
                    &format!("Refused or cut after {}.", ByteFormat::string(offset)),
                    "bench-total",
                    Some(took),
                    offset,
                );
            } else {
                io.ok(
                    &format!("Window {}", ByteFormat::string(size)),
                    &format!("{} in {:.0} ms, {rate}.", ByteFormat::string(offset), took),
                    "bench-total",
                    Some(took),
                    offset,
                );
            }
        }
        io.state.lock().unwrap().file.clear();
        if fuji_props {
            let _ = io
                .set_prop(Fuji::COMPRESS_SMALL, &le::data16(0), "Set D226 = 0", "prep")
                .await;
        }
        io.finish().await;
        let summary = format!("Speed test: {}", results.join(" · "));
        io.ok("Speed test done", &summary, "done", Some(io.now()), 0);
        for f in &mut files {
            f.state = if f.handle == frame.handle {
                "tested".into()
            } else {
                "skipped".into()
            };
        }
        RunResult {
            ok: true,
            reason: "benchmarked".into(),
            summary,
            files,
        }
    }

    async fn copy(
        queue: &[CardFrame],
        mut files: Vec<FileResult>,
        io: &SessionIo,
        link: &Arc<dyn ByteLink>,
        options: &RunOptions,
    ) -> RunResult {
        let kind = options.kind;
        let usb = options.transport == Transport::Usb;
        let name = if kind == ClientKind::Bridge {
            "Fuji Bridge"
        } else {
            "XApp"
        };
        let mut copied_bytes = 0usize;
        let mut transfer_ms = 0.0f64;

        let fuji_props = kind == ClientKind::Bridge && !usb;
        if fuji_props {
            if options.preview.is_none()
                && let Some(rate) = options.size.rate()
            {
                let _ = io
                    .set_prop(
                        Fuji::RESIZE_RATE,
                        &le::data16(rate),
                        &format!("Set D22E = {rate}"),
                        "prep",
                    )
                    .await;
                {
                    let mut st = io.state.lock().unwrap();
                    st.resize_rate = Some(rate);
                    st.real_size_info = true;
                }
                let _ = io
                    .set_prop(Fuji::CORRECT_SIZE, &le::data16(1), "Set D227 = 1", "prep")
                    .await;
            }
            let fc = io.force_compression();
            let _ = io
                .set_prop(
                    Fuji::COMPRESS_SMALL,
                    &le::data16(fc),
                    &format!("Set D226 = {fc}"),
                    "prep",
                )
                .await;
            if let Some(t) = options.transfer_timeout {
                link.set_read_timeout(t);
            }
        }

        if let Some(sizes) = &options.benchmark {
            return Self::bench(sizes, queue, files, io, link, options, fuji_props).await;
        }

        for (index, frame) in queue.iter().enumerate() {
            if options.control.is_aborted() {
                return Self::stop(files, io).await;
            }
            let file_start = io.now();
            io.state.lock().unwrap().file = if options.live {
                format!("#{}", frame.handle)
            } else {
                frame.name.clone()
            };
            if let Some(cb) = &options.progress {
                cb(LiveProgress {
                    index,
                    count: queue.len(),
                    name: frame.name.clone(),
                    got: 0,
                    total: frame.bytes,
                    bytes_per_second: 0.0,
                    copied_bytes,
                });
            }

            let mut fast: Option<(String, usize, Option<String>)> = None;
            let try_fast = {
                let st = io.state.lock().unwrap();
                fuji_props && st.resize_rate.is_none() && !st.slow_info_only
            };
            if try_fast {
                let quick_start = io.now();
                fast = io
                    .quick_description(frame.handle, options.preview.is_some())
                    .await;
                if let Some((ref fname, fsize, _)) = fast {
                    io.ok(
                        &format!("Described #{}", frame.handle),
                        &format!(
                            "{fname}, {} from object properties, no GetObjectInfo.",
                            ByteFormat::string(fsize)
                        ),
                        "info",
                        Some(io.now() - quick_start),
                        fsize,
                    );
                } else {
                    io.state.lock().unwrap().slow_info_only = true;
                    io.note(
                        "Object properties",
                        "The body did not give a name and size by property. GetObjectInfo from now on.",
                        "info",
                        None,
                        0,
                        &[],
                    );
                }
            }

            let mut info = Vec::new();
            if let Some((ref fname, _, _)) = fast {
                files[index].name = fname.clone();
                io.state.lock().unwrap().file = fname.clone();
            } else {
                let title = if options.live {
                    format!("GetObjectInfo #{}", frame.handle)
                } else {
                    format!("GetObjectInfo {}", frame.name)
                };
                match io
                    .get_data(Fuji::GET_OBJECT_INFO, &[frame.handle], &title, "prep")
                    .await
                {
                    Ok(d) => info = d,
                    Err(LinkError::Response(rc)) => {
                        if options.live && rc == Fuji::INVALID_OBJECT {
                            files[index].state = "skipped".into();
                            io.note(
                                &format!("Skip handle {}", frame.handle),
                                "GetObjectInfo returned 0x2009. The rest of the list is still copied.",
                                "file",
                                None,
                                0,
                                &[],
                            );
                            continue;
                        }
                        files[index].state = "lost".into();
                        let summary = format!(
                            "GetObjectInfo rejected handle {} (0x{rc:x}).",
                            frame.handle
                        );
                        io.fail(&format!("ObjectInfo {}", frame.name), &summary, "", None, 0);
                        link.close().await;
                        return RunResult {
                            ok: false,
                            reason: "object-info".into(),
                            summary,
                            files,
                        };
                    }
                    Err(err) => {
                        link.close().await;
                        return RunResult {
                            ok: false,
                            reason: "link".into(),
                            summary: format!("GetObjectInfo failed. {err}"),
                            files,
                        };
                    }
                }
                if let Some(filename) = ObjectInfo::filename(&info)
                    && let Some(base) = Path::new(&filename).file_name().and_then(|s| s.to_str())
                    && !base.is_empty()
                    && base != "."
                    && base != ".."
                {
                    files[index].name = base.to_string();
                    io.state.lock().unwrap().file = base.to_string();
                }
            }

            if usb && ObjectInfo::is_folder(&info) {
                files[index].state = "skipped".into();
                continue;
            }

            // Format filter (JPG only / JPG + RAW / RAW only) applies during imports, never during browse.
            if options.preview.is_none()
                && options.only.is_none()
                && !options.format.accepts(&files[index].name)
            {
                files[index].state = "skipped".into();
                continue;
            }

            let mut reported = fast
                .as_ref()
                .map(|(_, sz, _)| *sz)
                .or_else(|| {
                    if usb {
                        ObjectInfo::standard_size(&info)
                    } else {
                        ObjectInfo::compressed_size(&info)
                    }
                })
                .unwrap_or(0);

            let need_real_size = fast.is_none()
                && fuji_props
                && !io.state.lock().unwrap().real_size_info;
            if need_real_size {
                if let Some(sz) = io.object_size(frame.handle, Fuji::OBJECT_SIZE).await
                    && sz > 0
                {
                    reported = sz;
                } else {
                    io.state.lock().unwrap().real_size_info = true;
                    let _ = io
                        .set_prop(Fuji::CORRECT_SIZE, &le::data16(1), "Set D227 = 1", "prep")
                        .await;
                    if let Ok(again) = io
                        .get_data(
                            Fuji::GET_OBJECT_INFO,
                            &[frame.handle],
                            &format!("GetObjectInfo {}", files[index].name),
                            "prep",
                        )
                        .await
                    {
                        info = again;
                        reported = ObjectInfo::compressed_size(&info).unwrap_or(0);
                    }
                }
            }

            let is_resizing = io.state.lock().unwrap().resize_rate.is_some();
            if fuji_props
                && is_resizing
                && let Some(sz) = io
                    .object_size(frame.handle, Fuji::COMPRESSED_OBJECT_SIZE)
                    .await
                && sz > 0
                && sz < reported
            {
                io.note(
                    "Resized size",
                    &format!(
                        "{} instead of the original's {}.",
                        ByteFormat::string(sz),
                        ByteFormat::string(reported)
                    ),
                    "info",
                    None,
                    sz,
                    &[],
                );
                reported = sz;
            }

            if (fast.is_none() && info.len() < 17) || reported == 0 {
                if options.live {
                    files[index].state = "skipped".into();
                    continue;
                }
                files[index].state = "lost".into();
                let summary = format!(
                    "GetObjectInfo for {} had no compressed_size. Refusing to guess the length from the card list.",
                    frame.name
                );
                io.fail(&format!("ObjectInfo {}", frame.name), &summary, "", None, 0);
                link.close().await;
                return RunResult {
                    ok: false,
                    reason: "object-info".into(),
                    summary,
                    files,
                };
            }

            if let Some(preview_cb) = &options.preview {
                let mut thumb = io
                    .get_data(
                        Fuji::GET_THUMB,
                        &[frame.handle],
                        &format!("GetThumb {}", files[index].name),
                        "thumb",
                    )
                    .await
                    .unwrap_or_default();
                let should_retry_thumb =
                    thumb.is_empty() && fast.is_some() && !io.state.lock().unwrap().tried_thumb_fallback;
                if should_retry_thumb {
                    io.state.lock().unwrap().tried_thumb_fallback = true;
                    if let Ok(described) = io
                        .get_data(
                            Fuji::GET_OBJECT_INFO,
                            &[frame.handle],
                            &format!("GetObjectInfo #{}", frame.handle),
                            "prep",
                        )
                        .await
                    {
                        info = described;
                        thumb = io
                            .get_data(
                                Fuji::GET_THUMB,
                                &[frame.handle],
                                &format!("GetThumb {}", files[index].name),
                                "thumb",
                            )
                            .await
                            .unwrap_or_default();
                        if !thumb.is_empty() {
                            io.state.lock().unwrap().slow_info_only = true;
                        }
                    }
                }
                let head = io
                    .get_data(
                        Fuji::GET_PARTIAL,
                        &[frame.handle, 0, 4096],
                        &format!("EXIF head {}", files[index].name),
                        "thumb",
                    )
                    .await
                    .unwrap_or_default();
                let captured = fast
                    .as_ref()
                    .and_then(|(_, _, d)| d.clone())
                    .or_else(|| ObjectInfo::capture_date(&info));
                preview_cb(CardPhoto {
                    handle: frame.handle,
                    name: files[index].name.clone(),
                    bytes: reported,
                    captured,
                    thumb,
                    orientation: Exif::orientation(&head).unwrap_or(1),
                });
                files[index].total = reported;
                files[index].state = "previewed".into();
                continue;
            }

            if kind == ClientKind::Bridge
                && options.skip_existing
                && let Some(dir) = &options.save_directory
            {
                let path = dir.join(&files[index].name);
                let size = fs::metadata(&path).ok().map(|m| m.len() as usize);
                let whole = FileCheck::complete(&path, if is_resizing { None } else { Some(reported) });
                if !whole && size.unwrap_or(0) > 0 {
                    io.note(
                        "Broken copy",
                        &format!(
                            "{} on disk is not a whole file. Fetching it again.",
                            files[index].name
                        ),
                        "file",
                        None,
                        0,
                        &[],
                    );
                }
                if whole && (size == Some(reported) || (is_resizing && size.unwrap_or(0) > 0)) {
                    files[index].got = reported;
                    files[index].total = reported;
                    files[index].state = "already".into();
                    io.note(
                        "Already here",
                        &format!(
                            "{}, {}. Not asked again.",
                            files[index].name,
                            ByteFormat::string(reported)
                        ),
                        "file",
                        Some(io.now() - file_start),
                        0,
                        &[],
                    );
                    continue;
                }
            }

            if kind == ClientKind::XApp {
                let ex = io
                    .partial(frame.handle, 0, reported, &frame.name, "partial")
                    .await;
                files[index].got = ex.payload.len();
                if !ex.completed {
                    files[index].state = "lost".into();
                    io.fail(
                        "Socket quiet",
                        "XApp drops the partial and closes the session. The rest of the card is never asked for.",
                        "",
                        None,
                        0,
                    );
                    link.close().await;
                    return RunResult {
                        ok: false,
                        reason: "stall".into(),
                        summary: format!(
                            "XApp stopped {} into {} and threw the bytes away.",
                            ByteFormat::string(ex.payload.len()),
                            frame.name
                        ),
                        files,
                    };
                }
                if !Fuji::okay(ex.response) {
                    files[index].state = "lost".into();
                    let summary = format!(
                        "GetPartialObject for {} was rejected (0x{:x}).",
                        frame.name, ex.response
                    );
                    io.fail("Partial rejected", &summary, "", None, 0);
                    link.close().await;
                    return RunResult {
                        ok: false,
                        reason: "partial".into(),
                        summary,
                        files,
                    };
                }
                files[index].state = if ex.payload.len() >= frame.bytes {
                    "full".into()
                } else {
                    "partial".into()
                };
                continue;
            }

            let mut total = reported;
            let mut short_end: Option<usize> = None;
            let mut ended_early = false;
            let mut sink = if let Some(dir) = &options.save_directory {
                match PartFile::open(dir, &files[index].name, total) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        files[index].state = "lost".into();
                        io.fail(
                            "Save failed",
                            &format!("Could not open {} for writing. {e}", files[index].name),
                            "save",
                            None,
                            0,
                        );
                        continue;
                    }
                }
            } else {
                None
            };

            let mut offset = sink.as_ref().map(|s| s.length()).unwrap_or(0);
            if offset > 0 {
                io.note(
                    &format!("Resuming {}", files[index].name),
                    &format!(
                        "{} already on disk from an earlier run. Asking only for the rest.",
                        ByteFormat::string(offset)
                    ),
                    "resume",
                    None,
                    offset,
                    &[],
                );
            }
            let resumed_at = offset;
            let mut stalls = 0usize;
            let mut stuck = 0usize;
            let pull_start = io.now();

            while offset < total {
                if options.control.is_aborted() {
                    if let Some(s) = sink.take() {
                        s.close();
                    }
                    return Self::stop(files, io).await;
                }
                let ask = options.window.min(total - offset);
                let ex = io
                    .partial(frame.handle, offset, ask, &files[index].name, "partial")
                    .await;
                if !ex.completed {
                    stalls += 1;
                    stuck += 1;
                    if let Some(s) = sink.as_mut()
                        && let Err(e) = s.append(&ex.payload)
                    {
                        io.fail("Save failed", &e.to_string(), "save", None, 0);
                        files[index].state = "lost".into();
                        files[index].got = offset;
                        if let Some(s) = sink.take() {
                            s.close();
                        }
                        link.close().await;
                        return RunResult {
                            ok: false,
                            reason: "save".into(),
                            summary: format!("Could not write {} to disk.", files[index].name),
                            files,
                        };
                    }
                    offset += ex.payload.len();
                    let extra = Self::misalignment(offset, total);
                    if extra > 0 {
                        offset -= extra;
                        if let Some(s) = sink.as_mut() {
                            let _ = s.truncate(offset);
                        }
                        io.note(
                            &format!("Realigned to {offset}"),
                            &format!(
                                "Dropped {extra} B so the next GetPartialObject starts on a 512-byte boundary."
                            ),
                            "realign",
                            None,
                            extra,
                            &[],
                        );
                    }
                    files[index].got = offset;
                    if stuck > 4 {
                        io.fail(
                            "Socket stayed quiet",
                            &format!(
                                "Gave up after {stuck} reconnects in a row without a window getting through."
                            ),
                            "reconnect",
                            None,
                            0,
                        );
                        files[index].state = "lost".into();
                        if let Some(s) = sink.take() {
                            s.close();
                        }
                        link.close().await;
                        return RunResult {
                            ok: false,
                            reason: "stall".into(),
                            summary: format!(
                                "The camera stopped answering {} into {}.",
                                ByteFormat::string(offset),
                                frame.name
                            ),
                            files,
                        };
                    }
                    io.fail(
                        "TCP stall",
                        &format!(
                            "{} is in hand. Re-opening the link from that offset. {}",
                            ByteFormat::string(offset),
                            ex.error.map(|e| e.to_string()).unwrap_or_default()
                        ),
                        "reconnect",
                        None,
                        0,
                    );
                    link.close().await;
                    let resume_desc =
                        format!("{} at {}", files[index].name, ByteFormat::string(offset));
                    if let Some(err) = Self::reconnect(io, link, options, &resume_desc).await {
                        files[index].state = "lost".into();
                        if let Some(s) = sink.take() {
                            s.close();
                        }
                        link.close().await;
                        return RunResult {
                            ok: false,
                            reason: "link".into(),
                            summary: format!("Reconnect failed. {err}"),
                            files,
                        };
                    }
                    continue;
                }

                if !Fuji::okay(ex.response) {
                    let summary = format!(
                        "GetPartialObject for {} was rejected (0x{:x}).",
                        frame.name, ex.response
                    );
                    io.fail("Partial rejected", &summary, "", None, 0);
                    files[index].state = "lost".into();
                    files[index].got = offset;
                    if let Some(s) = sink.take() {
                        s.close();
                    }
                    link.close().await;
                    return RunResult {
                        ok: false,
                        reason: "partial".into(),
                        summary,
                        files,
                    };
                }

                if ex.payload.is_empty() {
                    if offset > 0 {
                        io.note(
                            &format!("End of file at {}", ByteFormat::string(offset)),
                            &format!(
                                "The body has nothing past {offset} although it announced {total}. Taking that as the end."
                            ),
                            "eof",
                            None,
                            0,
                            &[],
                        );
                        total = offset;
                        ended_early = true;
                        break;
                    }
                    let summary = format!("GetPartialObject returned no bytes for {}.", frame.name);
                    io.fail("Empty partial", &summary, "", None, 0);
                    files[index].state = "lost".into();
                    if let Some(s) = sink.take() {
                        s.close();
                    }
                    link.close().await;
                    return RunResult {
                        ok: false,
                        reason: "partial".into(),
                        summary,
                        files,
                    };
                }

                if let Some(s) = sink.as_mut()
                    && let Err(e) = s.append(&ex.payload)
                {
                    io.fail("Save failed", &e.to_string(), "save", None, 0);
                    files[index].state = "lost".into();
                    if let Some(s) = sink.take() {
                        s.close();
                    }
                    link.close().await;
                    return RunResult {
                        ok: false,
                        reason: "save".into(),
                        summary: format!("Could not write {} to disk.", files[index].name),
                        files,
                    };
                }
                stuck = 0;
                offset += ex.payload.len();
                if ex.payload.len() < ask && offset < total {
                    if short_end == Some(offset) {
                        io.note(
                            &format!("End of file at {}", ByteFormat::string(offset)),
                            &format!(
                                "Twice the body stopped at {offset} of the announced {total}. Taking that as the end."
                            ),
                            "eof",
                            None,
                            0,
                            &[],
                        );
                        total = offset;
                        ended_early = true;
                        break;
                    }
                    short_end = Some(offset);
                }
                let extra = Self::misalignment(offset, total);
                if extra > 0 {
                    offset -= extra;
                    if let Some(s) = sink.as_mut() {
                        let _ = s.truncate(offset);
                    }
                    io.note(
                        &format!("Realigned to {offset}"),
                        &format!(
                            "Dropped {extra} B so the next GetPartialObject starts on a 512-byte boundary."
                        ),
                        "realign",
                        None,
                        extra,
                        &[],
                    );
                }
                files[index].got = offset;
                let secs = ((io.now() - pull_start) / 1000.0).max(0.001);
                if let Some(cb) = &options.progress {
                    cb(LiveProgress {
                        index,
                        count: queue.len(),
                        name: files[index].name.clone(),
                        got: offset,
                        total,
                        bytes_per_second: (offset.saturating_sub(resumed_at)) as f64 / secs,
                        copied_bytes: copied_bytes + offset,
                    });
                }
            }

            let pull_ms = io.now() - pull_start;
            transfer_ms += pull_ms;
            copied_bytes += offset.saturating_sub(resumed_at);
            let goal = if is_resizing {
                total
            } else if ended_early {
                reported
            } else if frame.bytes > 0 {
                frame.bytes
            } else {
                total
            };
            files[index].got = offset;
            files[index].total = goal;
            files[index].state = if goal > 0 && offset >= goal {
                "full".into()
            } else {
                "partial".into()
            };

            if let Some(s) = sink.take() {
                let save_start = io.now();
                let dest = s.destination.clone();
                match s.finish() {
                    Ok(()) => {
                        if !FileCheck::complete(&dest, if is_resizing { None } else { Some(offset) })
                        {
                            let _ = fs::remove_file(&dest);
                            files[index].state = "corrupt".into();
                            io.fail(
                                "Incomplete file",
                                &format!(
                                    "{}: {} received but integrity check failed. Not kept.",
                                    files[index].name,
                                    ByteFormat::string(offset)
                                ),
                                "save",
                                None,
                                offset,
                            );
                        } else {
                            io.note(
                                &format!("Saved {}", files[index].name),
                                dest.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                                "save",
                                Some(io.now() - save_start),
                                offset,
                                &[],
                            );
                        }
                    }
                    Err(e) => {
                        io.fail(
                            "Save failed",
                            &format!("{}. {e}", files[index].name),
                            "save",
                            Some(io.now() - save_start),
                            0,
                        );
                    }
                }
            }
            io.ok(
                &format!("File {}", files[index].name),
                &format!(
                    "{} in {:.0} ms, {}. {stalls} stall{}.",
                    ByteFormat::string(offset.saturating_sub(resumed_at)),
                    pull_ms,
                    ByteFormat::rate(offset.saturating_sub(resumed_at) as f64, pull_ms),
                    if stalls == 1 { "" } else { "s" }
                ),
                "file",
                Some(io.now() - file_start),
                offset,
            );
        }

        io.state.lock().unwrap().file.clear();
        if fuji_props {
            let _ = io
                .set_prop(Fuji::COMPRESS_SMALL, &le::data16(0), "Set D226 = 0", "prep")
                .await;
            if io.state.lock().unwrap().real_size_info {
                let _ = io
                    .set_prop(Fuji::CORRECT_SIZE, &le::data16(0), "Set D227 = 0", "prep")
                    .await;
            }
        }
        io.finish().await;

        if options.preview.is_some() {
            let listed = files.iter().filter(|f| f.state == "previewed").count();
            let summary = format!(
                "{listed} photo{} on the camera.",
                if listed == 1 { "" } else { "s" }
            );
            io.ok("Card listed", &summary, "done", Some(io.now()), 0);
            return RunResult {
                ok: true,
                reason: "previewed".into(),
                summary,
                files,
            };
        }

        let short = files.iter().filter(|f| f.state == "partial").count();
        if short > 0 {
            let summary = format!(
                "Marked {short} file{} done short. D227 was never set, so the body under-reported the size.",
                if short == 1 { "" } else { "s" }
            );
            io.fail("Import finished short", &summary, "done", Some(io.now()), 0);
            return RunResult {
                ok: false,
                reason: "truncated".into(),
                summary,
                files,
            };
        }

        if usb {
            files.retain(|f| !(f.state == "skipped" && f.got == 0));
        }
        let copied = files.iter().filter(|f| f.state == "full").count();
        let already = files.iter().filter(|f| f.state == "already").count();
        if copied == 0 && already == 0 {
            let summary = "Nothing on the card could be copied.".to_string();
            io.fail("Nothing copied", &summary, "done", Some(io.now()), 0);
            return RunResult {
                ok: false,
                reason: "empty".into(),
                summary,
                files,
            };
        }

        let mut summary = format!(
            "{name} copied {copied} file{} off the card.",
            if copied == 1 { "" } else { "s" }
        );
        if already > 0 {
            summary.push_str(&format!(" {already} already here."));
        }
        let broken = files.iter().filter(|f| f.state == "corrupt").count();
        if broken > 0 {
            summary.push_str(&format!(
                " {broken} arrived incomplete and {} not kept.",
                if broken == 1 { "was" } else { "were" }
            ));
        }
        if copied_bytes > 0 && options.live {
            summary.push_str(&format!(
                " {} at {}.",
                ByteFormat::string(copied_bytes),
                ByteFormat::rate(copied_bytes as f64, transfer_ms)
            ));
        }
        io.ok(
            "Card session closed",
            &summary,
            "done",
            Some(io.now()),
            copied_bytes,
        );
        RunResult {
            ok: true,
            reason: "imported".into(),
            summary,
            files,
        }
    }

    pub async fn compare(frames: &[CardFrame]) -> Vec<CompareRow> {
        let cases = [
            (
                "flaky",
                "First init fails",
                Faults {
                    flaky_handshake: true,
                    ..Faults::NONE
                },
                true,
                false,
            ),
            (
                "ok",
                "Body is waiting for OK",
                Faults {
                    require_ok: true,
                    ..Faults::NONE
                },
                false,
                true,
            ),
            (
                "stall",
                "Wi-Fi dies mid-file",
                Faults {
                    stall_chunk: true,
                    ..Faults::NONE
                },
                true,
                false,
            ),
            (
                "size",
                "Size field stuck at 100 KB",
                Faults {
                    lie_about_size: true,
                    ..Faults::NONE
                },
                true,
                false,
            ),
            (
                "settle",
                "OpenSession before 50 ms",
                Faults {
                    impatient_open: true,
                    ..Faults::NONE
                },
                true,
                false,
            ),
        ];
        let mut rows = Vec::with_capacity(cases.len());
        for (id, fault, faults, auto_ok, probe) in cases {
            let xapp = Self::run_one(ClientKind::XApp, frames, faults, auto_ok, probe).await;
            let bridge = Self::run_one(ClientKind::Bridge, frames, faults, auto_ok, probe).await;
            rows.push(CompareRow {
                id: id.into(),
                fault: fault.into(),
                xapp: xapp.summary,
                bridge: bridge.summary,
                xapp_ok: xapp.ok,
                bridge_ok: bridge.ok,
            });
        }
        rows
    }

    async fn run_one(
        kind: ClientKind,
        frames: &[CardFrame],
        faults: Faults,
        auto_ok: bool,
        probe: bool,
    ) -> RunResult {
        let control = RunControl::new(auto_ok);
        let body = VirtualBody::new(faults, control.clone(), frames.to_vec());
        let link: Arc<dyn ByteLink> = Arc::new(VirtualLink::new(body));
        let opts = RunOptions {
            kind,
            frames: frames.to_vec(),
            faults,
            control,
            probe_ok: probe,
            ..Default::default()
        };
        Self::run(link, opts, Arc::new(|_| {})).await
    }

    async fn stop(files: Vec<FileResult>, io: &SessionIo) -> RunResult {
        io.fail(
            "Stopped",
            "Bytes already kept stay on the frames that finished.",
            "",
            None,
            0,
        );
        io.link.close().await;
        RunResult {
            ok: false,
            reason: "aborted".into(),
            summary: "Stopped.".into(),
            files,
        }
    }
}
