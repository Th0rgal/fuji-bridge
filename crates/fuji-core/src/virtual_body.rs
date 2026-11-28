use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::bytes::{CardFrame, Fuji, FujiArray, ObjectInfo, Packets, PtpString, le};
use crate::link::{ByteLink, LinkError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Faults {
    pub flaky_handshake: bool,
    pub require_ok: bool,
    pub stall_chunk: bool,
    pub lie_about_size: bool,
    pub impatient_open: bool,
}

impl Default for Faults {
    fn default() -> Self {
        Self {
            flaky_handshake: true,
            require_ok: true,
            stall_chunk: true,
            lie_about_size: true,
            impatient_open: false,
        }
    }
}

impl Faults {
    pub const NONE: Self = Self {
        flaky_handshake: false,
        require_ok: false,
        stall_chunk: false,
        lie_about_size: false,
        impatient_open: false,
    };
}

#[derive(Default)]
pub struct RunControl {
    pub aborted: AtomicBool,
    pub ok: AtomicBool,
}

impl RunControl {
    pub fn new(ok: bool) -> Arc<Self> {
        Arc::new(Self {
            aborted: AtomicBool::new(false),
            ok: AtomicBool::new(ok),
        })
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Relaxed)
    }

    pub fn is_ok(&self) -> bool {
        self.ok.load(Ordering::Relaxed)
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Relaxed);
    }

    pub fn grant_ok(&self) {
        self.ok.store(true, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone)]
pub enum Reply {
    Silent,
    Bytes(Vec<u8>),
    Stall(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoSeen {
    pub handle: u32,
    pub compress: u16,
    pub correct: u16,
    pub reported: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartialAsk {
    pub handle: u32,
    pub offset: usize,
    pub ask: usize,
}

/// In-process X100VI camera simulator for deterministic protocol tests and fault injection.
pub struct VirtualBody {
    pub faults: Faults,
    pub control: Arc<RunControl>,
    pub frames: Vec<CardFrame>,
    state: Mutex<VirtualBodyState>,
}

struct VirtualBodyState {
    deleted: Vec<u32>,
    protected: HashSet<u32>,
    init_count: usize,
    correct_size: u16,
    stall_armed: bool,
    pending_set: Option<u32>,
    fail_next_init: bool,
    open_tids: Vec<u32>,
    partials: Vec<PartialAsk>,
    compress_small: u16,
    resize_rate: Option<u16>,
    listed_handles: Option<Vec<u32>>,
    info_seen: Vec<InfoSeen>,
    short_window: Option<usize>,
    answers_object_size: bool,
    answers_object_props: bool,
    announces_original_when_resizing: bool,
}

impl VirtualBody {
    pub fn new(faults: Faults, control: Arc<RunControl>, frames: Vec<CardFrame>) -> Arc<Self> {
        Arc::new(Self {
            faults,
            control,
            frames,
            state: Mutex::new(VirtualBodyState {
                deleted: Vec::new(),
                protected: HashSet::new(),
                init_count: 0,
                correct_size: 0,
                stall_armed: faults.stall_chunk,
                pending_set: None,
                fail_next_init: false,
                open_tids: Vec::new(),
                partials: Vec::new(),
                compress_small: 0,
                resize_rate: None,
                listed_handles: None,
                info_seen: Vec::new(),
                short_window: None,
                answers_object_size: true,
                answers_object_props: false,
                announces_original_when_resizing: false,
            }),
        })
    }

    pub fn set_listed_handles(&self, handles: Option<Vec<u32>>) {
        self.state.lock().unwrap().listed_handles = handles;
    }

    pub fn set_protected(&self, handles: impl IntoIterator<Item = u32>) {
        self.state.lock().unwrap().protected = handles.into_iter().collect();
    }

    pub fn set_short_window(&self, size: Option<usize>) {
        self.state.lock().unwrap().short_window = size;
    }

    pub fn set_answers_object_size(&self, v: bool) {
        self.state.lock().unwrap().answers_object_size = v;
    }

    pub fn set_answers_object_props(&self, v: bool) {
        self.state.lock().unwrap().answers_object_props = v;
    }

    pub fn set_announces_original_when_resizing(&self, v: bool) {
        self.state
            .lock()
            .unwrap()
            .announces_original_when_resizing = v;
    }

    pub fn deleted(&self) -> Vec<u32> {
        self.state.lock().unwrap().deleted.clone()
    }

    pub fn open_tids(&self) -> Vec<u32> {
        self.state.lock().unwrap().open_tids.clone()
    }

    pub fn partials(&self) -> Vec<PartialAsk> {
        self.state.lock().unwrap().partials.clone()
    }

    pub fn info_seen(&self) -> Vec<InfoSeen> {
        self.state.lock().unwrap().info_seen.clone()
    }

    pub fn compress_small(&self) -> u16 {
        self.state.lock().unwrap().compress_small
    }

    pub fn correct_size(&self) -> u16 {
        self.state.lock().unwrap().correct_size
    }

    pub fn resize_rate(&self) -> Option<u16> {
        self.state.lock().unwrap().resize_rate
    }

    pub fn note_connect(&self) {
        self.state.lock().unwrap().fail_next_init = self.faults.flaky_handshake;
    }

    fn camera_state(&self) -> u32 {
        if !self.faults.require_ok || self.control.is_ok() {
            2
        } else {
            0
        }
    }

    pub fn handle(&self, packet: &[u8]) -> Reply {
        if packet.len() < 8 {
            return Reply::Bytes(Vec::new());
        }
        let kind = le::u32_at(packet, 4);
        if packet.len() == 82 && kind == 1 {
            return self.handshake();
        }
        let mut st = self.state.lock().unwrap();
        if let Some(prop) = st.pending_set
            && Packets::ptp_type(packet) == 2
        {
            st.pending_set = None;
            Self::apply_set(&mut st, prop, Packets::payload(packet));
            let tid = Packets::ptp_tid(packet);
            return Reply::Bytes(Packets::response(Fuji::SET_PROP, tid, Fuji::OK));
        }
        if Packets::ptp_type(packet) != 1 {
            return Reply::Silent;
        }
        self.command(&mut st, packet)
    }

    fn handshake(&self) -> Reply {
        let mut st = self.state.lock().unwrap();
        st.init_count += 1;
        if st.fail_next_init {
            st.fail_next_init = false;
            let mut fail = vec![0u8; 16];
            le::put32(&mut fail, 0, 16);
            le::put32(&mut fail, 4, 5);
            return Reply::Bytes(fail);
        }
        let mut ack = vec![0u8; 82];
        le::put32(&mut ack, 0, 0x52);
        le::put32(&mut ack, 4, 2);
        for (i, unit) in "X100VI".encode_utf16().enumerate() {
            le::put16(&mut ack, 28 + i * 2, unit);
        }
        Reply::Bytes(ack)
    }

    fn command(&self, st: &mut VirtualBodyState, packet: &[u8]) -> Reply {
        let code = Packets::ptp_code(packet);
        let tid = Packets::ptp_tid(packet);
        let params: Vec<u32> = packet[12..]
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();

        match code {
            Fuji::OPEN_SESSION => {
                st.open_tids.push(tid);
                Reply::Bytes(Packets::response(code, tid, Fuji::OK))
            }
            Fuji::SET_PROP => {
                st.pending_set = Some(params.first().copied().unwrap_or(0));
                Reply::Silent
            }
            Fuji::GET_PROP => {
                let prop = params.first().copied().unwrap_or(0);
                let payload = self.prop_value(st, prop);
                let mut out = Packets::data_phase(code, tid, &payload);
                out.extend(Packets::response(code, tid, Fuji::OK));
                Reply::Bytes(out)
            }
            Fuji::DELETE_OBJECT => {
                let handle = params.first().copied().unwrap_or(0);
                if st.protected.contains(&handle) {
                    return Reply::Bytes(Packets::response(
                        code,
                        tid,
                        Fuji::OBJECT_WRITE_PROTECTED,
                    ));
                }
                if !self.frames.iter().any(|f| f.handle == handle) || st.deleted.contains(&handle) {
                    return Reply::Bytes(Packets::response(code, tid, Fuji::INVALID_OBJECT));
                }
                st.deleted.push(handle);
                Reply::Bytes(Packets::response(code, tid, Fuji::OK))
            }
            Fuji::GET_OBJECT_INFO => {
                let handle = params.first().copied().unwrap_or(0);
                let Some(frame) = self.frames.iter().find(|f| f.handle == handle) else {
                    return Reply::Bytes(Packets::response(code, tid, Fuji::INVALID_OBJECT));
                };
                let real = if st.announces_original_when_resizing {
                    frame.bytes
                } else {
                    Self::served(st, frame.bytes)
                };
                let reported = if self.faults.lie_about_size && st.correct_size == 0 {
                    Fuji::LIED_SIZE
                } else {
                    real
                };
                st.info_seen.push(InfoSeen {
                    handle,
                    compress: st.compress_small,
                    correct: st.correct_size,
                    reported,
                });
                let payload = ObjectInfo::payload(&frame.name, reported, Fuji::PARTIAL_MAX);
                let mut out = Packets::data_phase(code, tid, &payload);
                out.extend(Packets::response(code, tid, Fuji::OK));
                Reply::Bytes(out)
            }
            Fuji::GET_OBJECT_PROP_VALUE
                if st.answers_object_size
                    && params.len() > 1
                    && params[1] == Fuji::OBJECT_SIZE =>
            {
                let Some(frame) = self.frames.iter().find(|f| f.handle == params[0]) else {
                    return Reply::Bytes(Packets::response(code, tid, Fuji::INVALID_OBJECT));
                };
                let mut size = vec![0u8; 8];
                le::put32(&mut size, 0, Self::served(st, frame.bytes) as u32);
                let mut out = Packets::data_phase(code, tid, &size);
                out.extend(Packets::response(code, tid, Fuji::OK));
                Reply::Bytes(out)
            }
            Fuji::GET_OBJECT_PROP_VALUE
                if st.answers_object_props
                    && params.len() > 1
                    && (params[1] == Fuji::OBJECT_FILE_NAME || params[1] == Fuji::DATE_CREATED) =>
            {
                let Some(frame) = self.frames.iter().find(|f| f.handle == params[0]) else {
                    return Reply::Bytes(Packets::response(code, tid, Fuji::INVALID_OBJECT));
                };
                let val = if params[1] == Fuji::OBJECT_FILE_NAME {
                    PtpString::encode(&frame.name)
                } else {
                    PtpString::encode("20260924T195324")
                };
                let mut out = Packets::data_phase(code, tid, &val);
                out.extend(Packets::response(code, tid, Fuji::OK));
                Reply::Bytes(out)
            }
            Fuji::GET_OBJECT_PROP_VALUE => {
                Reply::Bytes(Packets::response(code, tid, Fuji::DEVICE_PROP_NOT_SUPPORTED))
            }
            Fuji::GET_THUMB => {
                let handle = params.first().copied().unwrap_or(0);
                if !self.frames.iter().any(|f| f.handle == handle) {
                    return Reply::Bytes(Packets::response(code, tid, Fuji::INVALID_OBJECT));
                }
                let mut out = Packets::data_phase(code, tid, &[0xff, 0xd8, 0, 0, 0xff, 0xd9]);
                out.extend(Packets::response(code, tid, Fuji::OK));
                Reply::Bytes(out)
            }
            Fuji::GET_PARTIAL => {
                let handle = params.first().copied().unwrap_or(0);
                let offset = params.get(1).copied().unwrap_or(0) as usize;
                let ask = params.get(2).copied().unwrap_or(0) as usize;
                let Some(frame) = self.frames.iter().find(|f| f.handle == handle) else {
                    return Reply::Bytes(Packets::response(code, tid, Fuji::INVALID_OBJECT));
                };
                st.partials.push(PartialAsk {
                    handle,
                    offset,
                    ask,
                });
                let total = Self::served(st, frame.bytes);
                let remain = total.saturating_sub(offset);
                let mut give = ask.min(remain);
                if let Some(short) = st.short_window
                    && short < give
                {
                    st.short_window = None;
                    give = short;
                }
                let is_raf = frame.name.to_ascii_lowercase().ends_with(".raf");
                if st.stall_armed && give > Fuji::STALL_BYTES {
                    st.stall_armed = false;
                    let payload = Self::synthetic_slice(is_raf, total, offset, Fuji::STALL_BYTES);
                    return Reply::Stall(Packets::data_phase(code, tid, &payload));
                }
                let payload = Self::synthetic_slice(is_raf, total, offset, give);
                let mut out = Packets::data_phase(code, tid, &payload);
                out.extend(Packets::response(code, tid, Fuji::OK));
                Reply::Bytes(out)
            }
            _ => Reply::Bytes(Packets::response(code, tid, Fuji::OK)),
        }
    }

    fn prop_value(&self, st: &VirtualBodyState, prop: u32) -> Vec<u8> {
        match prop {
            Fuji::EVENTS => {
                // D222 first, DF00 second: guards against reading offset 4 blindly.
                let mut data = vec![0u8; 14];
                le::put16(&mut data, 0, 2);
                le::put16(&mut data, 2, (Fuji::OBJECT_COUNT & 0xffff) as u16);
                le::put32(&mut data, 4, self.frames.len() as u32);
                le::put16(&mut data, 8, (Fuji::CAMERA_STATE & 0xffff) as u16);
                le::put32(&mut data, 10, self.camera_state());
                data
            }
            Fuji::OBJECT_VERSION | Fuji::REMOTE_VERSION => le::data32(0x0002_000c),
            Fuji::REMOTE_OBJECT_VERSION => le::data32(5),
            Fuji::IMAGE_GET_VERSION => le::data32(0x0002_000a),
            Fuji::REMOTE_PHOTO_VIEW => le::data32(1),
            Fuji::IMPORT_COUNT => le::data32(self.frames.len() as u32),
            Fuji::IMPORT_HANDLES => {
                let handles: Vec<u32> = st
                    .listed_handles
                    .clone()
                    .unwrap_or_else(|| self.frames.iter().map(|f| f.handle).collect());
                FujiArray::encode(&handles)
            }
            _ => le::data32(0),
        }
    }

    fn apply_set(st: &mut VirtualBodyState, prop: u32, payload: &[u8]) {
        let value = if payload.len() >= 2 {
            le::u16_at(payload, 0)
        } else {
            0
        };
        match prop {
            Fuji::CORRECT_SIZE => st.correct_size = value,
            Fuji::COMPRESS_SMALL => st.compress_small = value,
            Fuji::RESIZE_RATE => st.resize_rate = Some(value),
            _ => {}
        }
    }

    fn served(st: &VirtualBodyState, bytes: usize) -> usize {
        if st.compress_small == 1 {
            let div = if st.resize_rate == Some(0) { 16 } else { 8 };
            (bytes / div).max(1)
        } else {
            bytes
        }
    }

    fn synthetic_slice(is_raf: bool, total: usize, offset: usize, count: usize) -> Vec<u8> {
        let mut data = vec![0u8; count];
        if is_raf {
            for (i, &b) in Fuji::RAF_MAGIC.iter().enumerate() {
                if i >= offset && i < offset + count {
                    data[i - offset] = b;
                }
            }
        } else if total >= 4 {
            for (at, byte) in [
                (0usize, 0xffu8),
                (1, 0xd8),
                (total - 2, 0xff),
                (total - 1, 0xd9),
            ] {
                if at >= offset && at < offset + count {
                    data[at - offset] = byte;
                }
            }
        }
        data
    }
}

pub struct VirtualLink {
    pub body: Arc<VirtualBody>,
    state: Mutex<VirtualLinkState>,
}

#[derive(Default)]
struct VirtualLinkState {
    incoming: Vec<u8>,
    outgoing: VecDeque<u8>,
    stalled: bool,
}

impl VirtualLink {
    pub fn new(body: Arc<VirtualBody>) -> Self {
        Self {
            body,
            state: Mutex::new(VirtualLinkState::default()),
        }
    }
}

#[async_trait]
impl ByteLink for VirtualLink {
    async fn open(&self) -> Result<(), LinkError> {
        let mut st = self.state.lock().unwrap();
        st.incoming.clear();
        st.outgoing.clear();
        st.stalled = false;
        self.body.note_connect();
        Ok(())
    }

    async fn close(&self) {
        let mut st = self.state.lock().unwrap();
        st.incoming.clear();
        st.outgoing.clear();
        st.stalled = false;
    }

    async fn write(&self, data: &[u8]) -> Result<(), LinkError> {
        let mut st = self.state.lock().unwrap();
        st.incoming.extend_from_slice(data);
        while st.incoming.len() >= 4 {
            let len = le::u32_at(&st.incoming, 0) as usize;
            if len < 4 || st.incoming.len() < len {
                break;
            }
            let packet: Vec<u8> = st.incoming.drain(..len).collect();
            match self.body.handle(&packet) {
                Reply::Silent => {}
                Reply::Bytes(b) => st.outgoing.extend(b),
                Reply::Stall(b) => {
                    st.outgoing.extend(b);
                    st.stalled = true;
                }
            }
        }
        Ok(())
    }

    async fn read_exact(&self, count: usize) -> Result<Vec<u8>, LinkError> {
        let mut st = self.state.lock().unwrap();
        if st.outgoing.len() < count {
            if st.stalled {
                return Err(LinkError::Stalled);
            }
            return Err(LinkError::ShortRead);
        }
        Ok(st.outgoing.drain(..count).collect())
    }
}
