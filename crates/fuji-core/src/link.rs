use std::collections::VecDeque;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, TcpKeepalive, Type};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::bytes::{Fuji, Packets, le};

#[derive(Debug, Error, Clone)]
pub enum LinkError {
    #[error("Socket stalled")]
    Stalled,
    #[error("Short read")]
    ShortRead,
    #[error("Socket closed by the body")]
    Closed,
    #[error("Timed out {0}")]
    Timeout(String),
    #[error("Rejected")]
    Rejected,
    #[error("Bad packet length {0}")]
    BadLength(usize),
    #[error("Response 0x{0:04x}")]
    Response(u16),
    #[error("{0}")]
    Io(String),
}

pub type ObserveSink = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Per-window receive cadence: a long silence after the first byte indicates Wi-Fi interference.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowStats {
    pub receives: usize,
    pub longest_gap_ms: f64,
}

#[async_trait]
pub trait ByteLink: Send + Sync {
    async fn open(&self) -> Result<(), LinkError>;
    async fn write(&self, data: &[u8]) -> Result<(), LinkError>;
    async fn read_exact(&self, count: usize) -> Result<Vec<u8>, LinkError>;
    async fn close(&self);

    fn observe(&self, _sink: ObserveSink) {}
    fn set_read_timeout(&self, _timeout: Duration) {}
    fn mark_window(&self) {}
    fn window_stats(&self) -> Option<WindowStats> {
        None
    }
}

/// Real TCP transport for `192.168.0.1:55740` (or loopback `127.0.0.1` for tests).
///
/// Supports optional Linux `SO_BINDTODEVICE` (`bind_interface`) so `192.168.0.1` never leaks
/// over Ethernet or WireGuard (`wg-leanmesh0`), `TCP_NODELAY`, keepalive, and strict deadlines.
pub struct TcpLink {
    host: String,
    port: u16,
    connect_timeout: Duration,
    bind_interface: Option<String>,
    read_timeout: Mutex<Duration>,
    sink: Mutex<Option<ObserveSink>>,
    stream: tokio::sync::Mutex<Option<TcpStream>>,
    stats: Mutex<TcpWindowTracker>,
}

#[derive(Default)]
struct TcpWindowTracker {
    receives: usize,
    last_at: Option<Instant>,
    longest_gap: Duration,
}

impl TcpLink {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            connect_timeout: Duration::from_secs(8),
            bind_interface: None,
            read_timeout: Mutex::new(Duration::from_secs(10)),
            sink: Mutex::new(None),
            stream: tokio::sync::Mutex::new(None),
            stats: Mutex::new(TcpWindowTracker::default()),
        }
    }

    pub fn with_timeouts(mut self, connect: Duration, read: Duration) -> Self {
        self.connect_timeout = connect;
        *self.read_timeout.lock().unwrap() = read;
        self
    }

    /// Pin outgoing socket to a specific network interface (e.g. `"wlan0"` on NixOS).
    pub fn with_bind_interface(mut self, iface: Option<String>) -> Self {
        self.bind_interface = iface;
        self
    }

    fn emit(&self, title: &str, detail: &str) {
        if let Some(sink) = self.sink.lock().unwrap().as_ref() {
            sink(title, detail);
        }
    }

    fn record_receive(&self) {
        let now = Instant::now();
        let mut st = self.stats.lock().unwrap();
        if let Some(prev) = st.last_at {
            let gap = now.saturating_duration_since(prev);
            if gap > st.longest_gap {
                st.longest_gap = gap;
            }
        }
        st.last_at = Some(now);
        st.receives += 1;
    }

    fn connect_blocking(
        addr: SocketAddr,
        timeout: Duration,
        iface: Option<&str>,
    ) -> std::io::Result<std::net::TcpStream> {
        let domain = match addr {
            SocketAddr::V4(_) => Domain::IPV4,
            SocketAddr::V6(_) => Domain::IPV6,
        };
        let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
        socket.set_nodelay(true)?;
        let _ = socket.set_recv_buffer_size(1_048_576);
        let keepalive = TcpKeepalive::new()
            .with_time(Duration::from_secs(2))
            .with_interval(Duration::from_secs(2));
        let _ = socket.set_tcp_keepalive(&keepalive);
        #[cfg(target_os = "linux")]
        if let Some(dev) = iface
            && !dev.is_empty()
        {
            socket.bind_device(Some(dev.as_bytes()))?;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = iface;

        socket.connect_timeout(&addr.into(), timeout)?;
        socket.set_nonblocking(true)?;
        Ok(socket.into())
    }
}

#[async_trait]
impl ByteLink for TcpLink {
    async fn open(&self) -> Result<(), LinkError> {
        self.close().await;
        let target = format!("{}:{}", self.host, self.port);
        let addr = target
            .to_socket_addrs()
            .map_err(|e| LinkError::Io(e.to_string()))?
            .next()
            .ok_or_else(|| LinkError::Io(format!("could not resolve {target}")))?;

        let iface = self.bind_interface.clone();
        if let Some(ref dev) = iface {
            self.emit(
                "Wi-Fi only",
                &format!(
                    "{} pinned to interface {} (SO_BINDTODEVICE).",
                    self.host, dev
                ),
            );
        }
        let timeout = self.connect_timeout;
        let started = Instant::now();
        let std_stream = tokio::task::spawn_blocking(move || {
            Self::connect_blocking(addr, timeout, iface.as_deref())
        })
        .await
        .map_err(|e| LinkError::Io(e.to_string()))?
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut {
                LinkError::Timeout(format!("connecting to {target}"))
            } else {
                LinkError::Io(e.to_string())
            }
        })?;
        let tokio_stream =
            TcpStream::from_std(std_stream).map_err(|e| LinkError::Io(e.to_string()))?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        self.emit("TCP ready", &format!("{target} in {ms:.0} ms."));
        *self.stream.lock().await = Some(tokio_stream);
        Ok(())
    }

    async fn write(&self, data: &[u8]) -> Result<(), LinkError> {
        let mut guard = self.stream.lock().await;
        let stream = guard.as_mut().ok_or(LinkError::Closed)?;
        let timeout = *self.read_timeout.lock().unwrap();
        match tokio::time::timeout(timeout, stream.write_all(data)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(LinkError::Io(e.to_string())),
            Err(_) => {
                self.emit("Timeout", "TCP write timed out.");
                Err(LinkError::Timeout("writing to the camera".into()))
            }
        }
    }

    async fn read_exact(&self, count: usize) -> Result<Vec<u8>, LinkError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut guard = self.stream.lock().await;
        let stream = guard.as_mut().ok_or(LinkError::Closed)?;
        let mut out = vec![0u8; count];
        let mut got = 0usize;
        while got < count {
            let timeout = *self.read_timeout.lock().unwrap();
            match tokio::time::timeout(timeout, stream.read(&mut out[got..])).await {
                Ok(Ok(0)) => return Err(LinkError::Closed),
                Ok(Ok(n)) => {
                    self.record_receive();
                    got += n;
                }
                Ok(Err(e)) => return Err(LinkError::Io(e.to_string())),
                Err(_) => {
                    let secs = timeout.as_secs_f64();
                    self.emit(
                        "Timeout",
                        &format!("No bytes received for {secs:.1} s (got {got}/{count})."),
                    );
                    return Err(LinkError::Timeout(format!(
                        "reading from {}:{}",
                        self.host, self.port
                    )));
                }
            }
        }
        Ok(out)
    }

    async fn close(&self) {
        let mut guard = self.stream.lock().await;
        if let Some(mut s) = guard.take() {
            let _ = s.shutdown().await;
        }
    }

    fn observe(&self, sink: ObserveSink) {
        *self.sink.lock().unwrap() = Some(sink);
    }

    fn set_read_timeout(&self, timeout: Duration) {
        *self.read_timeout.lock().unwrap() = timeout;
    }

    fn mark_window(&self) {
        *self.stats.lock().unwrap() = TcpWindowTracker::default();
    }

    fn window_stats(&self) -> Option<WindowStats> {
        let st = self.stats.lock().unwrap();
        Some(WindowStats {
            receives: st.receives,
            longest_gap_ms: st.longest_gap.as_secs_f64() * 1000.0,
        })
    }
}

/// Platform USB PTP camera backend (implemented by `nusb` on Linux, `UsbManager` on Android,
/// and `FakeUsbCamera` in tests).
#[async_trait]
pub trait PtpCamera: Send + Sync {
    async fn open_session(&self, timeout: Duration) -> Result<(), LinkError>;
    /// Send one PTP command container plus optional outgoing data phase, returning `(data_payload, response_container)`.
    async fn send(&self, command: &[u8], out: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>), LinkError>;
    async fn close_session(&self) {}
    fn observe(&self, _sink: ObserveSink) {}
}

/// A `ByteLink` over USB PTP: translates PTP containers written by `Importer` into single
/// `PtpCamera::send` transactions and feeds data + response containers back as bytes.
pub struct UsbLink<C: PtpCamera> {
    camera: Arc<C>,
    timeout: Duration,
    state: tokio::sync::Mutex<UsbLinkState>,
}

#[derive(Default)]
struct UsbLinkState {
    incoming: Vec<u8>,
    outgoing: VecDeque<u8>,
    held_set_prop: Option<Vec<u8>>,
}

impl<C: PtpCamera> UsbLink<C> {
    pub fn new(camera: Arc<C>, timeout: Duration) -> Self {
        Self {
            camera,
            timeout,
            state: tokio::sync::Mutex::new(UsbLinkState::default()),
        }
    }
}

#[async_trait]
impl<C: PtpCamera> ByteLink for UsbLink<C> {
    async fn open(&self) -> Result<(), LinkError> {
        {
            let mut st = self.state.lock().await;
            st.incoming.clear();
            st.outgoing.clear();
            st.held_set_prop = None;
        }
        self.camera.open_session(self.timeout).await
    }

    async fn write(&self, data: &[u8]) -> Result<(), LinkError> {
        let mut commands: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
        {
            let mut st = self.state.lock().await;
            st.incoming.extend_from_slice(data);
            while st.incoming.len() >= 12 {
                let len = le::u32_at(&st.incoming, 0) as usize;
                if len < 12 {
                    return Err(LinkError::BadLength(len));
                }
                if st.incoming.len() < len {
                    break;
                }
                let packet: Vec<u8> = st.incoming.drain(..len).collect();
                match Packets::ptp_type(&packet) {
                    1 if Packets::ptp_code(&packet) == Fuji::SET_PROP => {
                        st.held_set_prop = Some(packet);
                    }
                    1 => commands.push((packet, None)),
                    2 => {
                        if let Some(cmd) = st.held_set_prop.take() {
                            commands.push((cmd, Some(Packets::payload(&packet).to_vec())));
                        }
                    }
                    _ => {}
                }
            }
        }

        for (cmd, out) in commands {
            let code = Packets::ptp_code(&cmd);
            let tid = Packets::ptp_tid(&cmd);
            let (payload, response) =
                tokio::time::timeout(self.timeout, self.camera.send(&cmd, out.as_deref()))
                    .await
                    .map_err(|_| LinkError::Timeout("waiting for the camera on USB".into()))??;
            let rc = if response.len() >= 8 {
                le::u16_at(&response, 6)
            } else {
                Fuji::OK
            };
            let mut st = self.state.lock().await;
            if !payload.is_empty() {
                st.outgoing
                    .extend(Packets::data_phase(code, tid, &payload));
            }
            st.outgoing.extend(Packets::response(code, tid, rc));
        }
        Ok(())
    }

    async fn read_exact(&self, count: usize) -> Result<Vec<u8>, LinkError> {
        let mut st = self.state.lock().await;
        if st.outgoing.len() < count {
            return Err(LinkError::ShortRead);
        }
        Ok(st.outgoing.drain(..count).collect())
    }

    async fn close(&self) {
        let mut st = self.state.lock().await;
        st.incoming.clear();
        st.outgoing.clear();
        st.held_set_prop = None;
    }

    fn observe(&self, sink: ObserveSink) {
        self.camera.observe(sink);
    }
}
