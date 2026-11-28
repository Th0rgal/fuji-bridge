use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use fuji_core::bytes::le;
use fuji_core::link::ObserveSink;
use fuji_core::{Fuji, LinkError, Packets, PtpCamera};
use nusb::transfer::RequestBuffer;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsbCameraInfo {
    pub bus_id: String,
    pub address: u8,
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: String,
    pub serial: Option<String>,
}

/// Enumerate attached Fujifilm USB Still Image (PTP) cameras (`VID = 0x04cb`).
pub fn list_usb_cameras() -> Vec<UsbCameraInfo> {
    let Ok(devices) = nusb::list_devices() else {
        return Vec::new();
    };
    devices
        .filter(|d| d.vendor_id() == Fuji::USB_VENDOR_ID)
        .filter(|d| {
            d.interfaces()
                .any(|i| i.class() == Fuji::USB_CLASS_STILL_IMAGE)
        })
        .map(|d| UsbCameraInfo {
            bus_id: d.bus_number().to_string(),
            address: d.device_address(),
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            product: d
                .product_string()
                .map(str::to_string)
                .unwrap_or_else(|| format!("Fujifilm {:04x}", d.product_id())),
            serial: d.serial_number().map(str::to_string),
        })
        .collect()
}

struct OpenUsb {
    interface: nusb::Interface,
    ep_in: u8,
    ep_out: u8,
    max_packet: usize,
    product: String,
}

/// Raw Linux USB Bulk PTP transport via `nusb`.
///
/// Unlike macOS `ImageCaptureCore`, there is zero 32-second card-indexing wait on plug-in:
/// `open_session` claims the Still Image interface, issues a single `OpenSession(1)` and hands
/// control straight to `fuji-core`'s 1 MiB / 512-byte-aligned reader loop.
pub struct LinuxUsbCamera {
    inner: tokio::sync::Mutex<Option<OpenUsb>>,
    sink: Mutex<Option<ObserveSink>>,
}

impl Default for LinuxUsbCamera {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxUsbCamera {
    pub fn new() -> Self {
        Self {
            inner: tokio::sync::Mutex::new(None),
            sink: Mutex::new(None),
        }
    }

    fn emit(&self, title: &str, detail: &str) {
        if let Some(sink) = self.sink.lock().unwrap().as_ref() {
            sink(title, detail);
        }
    }

    async fn read_container(usb: &OpenUsb) -> Result<Vec<u8>, LinkError> {
        let first_len = 64 * 1024usize.max(usb.max_packet);
        let first = usb
            .interface
            .bulk_in(usb.ep_in, RequestBuffer::new(first_len))
            .await
            .into_result()
            .map_err(|e| LinkError::Io(format!("USB bulk IN failed: {e}")))?;
        if first.len() < 12 {
            return Err(LinkError::ShortRead);
        }
        let total = le::u32_at(&first, 0) as usize;
        if !(12..=Fuji::WINDOW_MAX + 65_536).contains(&total) {
            return Err(LinkError::BadLength(total));
        }
        let mut buf = Vec::with_capacity(total);
        buf.extend_from_slice(&first);
        while buf.len() < total {
            let remain = total - buf.len();
            let ask = remain.min(1024 * 1024);
            let chunk = usb
                .interface
                .bulk_in(usb.ep_in, RequestBuffer::new(ask))
                .await
                .into_result()
                .map_err(|e| LinkError::Io(format!("USB bulk IN continuation failed: {e}")))?;
            if chunk.is_empty() {
                return Err(LinkError::ShortRead);
            }
            buf.extend_from_slice(&chunk);
        }
        buf.truncate(total);
        Ok(buf)
    }

    async fn send_raw(
        usb: &OpenUsb,
        command: &[u8],
        out: Option<&[u8]>,
    ) -> Result<(Vec<u8>, Vec<u8>), LinkError> {
        usb.interface
            .bulk_out(usb.ep_out, command.to_vec())
            .await
            .into_result()
            .map_err(|e| LinkError::Io(format!("USB bulk OUT command failed: {e}")))?;

        if let Some(out_payload) = out {
            let code = Packets::ptp_code(command);
            let tid = Packets::ptp_tid(command);
            let phase = Packets::data_phase(code, tid, out_payload);
            usb.interface
                .bulk_out(usb.ep_out, phase)
                .await
                .into_result()
                .map_err(|e| LinkError::Io(format!("USB bulk OUT data phase failed: {e}")))?;
        }

        let first = Self::read_container(usb).await?;
        match Packets::ptp_type(&first) {
            2 => {
                let payload = Packets::payload(&first).to_vec();
                let resp = Self::read_container(usb).await?;
                Ok((payload, resp))
            }
            3 => Ok((Vec::new(), first)),
            other => Err(LinkError::Io(format!(
                "Unexpected USB PTP container type {other}"
            ))),
        }
    }
}

#[async_trait]
impl PtpCamera for LinuxUsbCamera {
    async fn open_session(&self, _timeout: Duration) -> Result<(), LinkError> {
        let mut guard = self.inner.lock().await;
        if guard.is_some() {
            return Ok(());
        }

        let dev_info = nusb::list_devices()
            .map_err(|e| LinkError::Io(format!("nusb list failed: {e}")))?
            .find(|d| {
                d.vendor_id() == Fuji::USB_VENDOR_ID
                    && d.interfaces()
                        .any(|i| i.class() == Fuji::USB_CLASS_STILL_IMAGE)
            })
            .ok_or_else(|| LinkError::Timeout("finding a Fujifilm camera on USB".into()))?;

        let product = dev_info
            .product_string()
            .map(str::to_string)
            .unwrap_or_else(|| format!("Fujifilm {:04x}", dev_info.product_id()));
        let device = dev_info.open().map_err(|e| {
            LinkError::Io(format!(
                "Could not open USB camera ({product}): {e}. Check udev permissions for VID 0x04cb."
            ))
        })?;

        let cfg = device
            .active_configuration()
            .map_err(|e| LinkError::Io(format!("No active USB configuration: {e}")))?;
        let mut chosen = None;
        for iface in cfg.interfaces() {
            for alt in iface.alt_settings() {
                if alt.class() == Fuji::USB_CLASS_STILL_IMAGE {
                    let mut ep_in = None;
                    let mut ep_out = None;
                    let mut max_packet = 512usize;
                    for ep in alt.endpoints() {
                        if ep.transfer_type() == nusb::transfer::EndpointType::Bulk {
                            match ep.direction() {
                                nusb::transfer::Direction::In => {
                                    ep_in = Some(ep.address());
                                    max_packet = ep.max_packet_size().max(512);
                                }
                                nusb::transfer::Direction::Out => {
                                    ep_out = Some(ep.address());
                                }
                            }
                        }
                    }
                    if let (Some(i), Some(o)) = (ep_in, ep_out) {
                        chosen = Some((iface.interface_number(), i, o, max_packet));
                        break;
                    }
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        let (iface_num, ep_in, ep_out, max_packet) = chosen
            .ok_or_else(|| LinkError::Io("Camera has no USB Still Image bulk endpoints".into()))?;

        let interface = device.detach_and_claim_interface(iface_num).map_err(|e| {
            LinkError::Io(format!(
                "Could not claim PTP interface {iface_num}: {e} (is gvfs-gphoto2 holding the camera?)"
            ))
        })?;

        let usb = OpenUsb {
            interface,
            ep_in,
            ep_out,
            max_packet,
            product: product.clone(),
        };

        // Open PTP session 1 (accepts OK or SessionAlreadyOpen).
        let open_cmd = Packets::command(Fuji::OPEN_SESSION, 0, &[1]);
        let (_, resp) = Self::send_raw(&usb, &open_cmd, None).await?;
        let rc = Packets::ptp_code(&resp);
        if !Fuji::okay(rc) {
            return Err(LinkError::Response(rc));
        }

        self.emit(
            "USB session open",
            &format!("{product} via nusb bulk (ep IN 0x{ep_in:02x}, OUT 0x{ep_out:02x})."),
        );
        *guard = Some(usb);
        Ok(())
    }

    async fn send(&self, command: &[u8], out: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>), LinkError> {
        let guard = self.inner.lock().await;
        let usb = guard.as_ref().ok_or(LinkError::Closed)?;
        Self::send_raw(usb, command, out).await
    }

    async fn close_session(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(usb) = guard.take() {
            let close_cmd = Packets::command(Fuji::CLOSE_SESSION, 0, &[]);
            let _ = Self::send_raw(&usb, &close_cmd, None).await;
            self.emit("USB session closed", &usb.product);
        }
    }

    fn observe(&self, sink: ObserveSink) {
        *self.sink.lock().unwrap() = Some(sink);
    }
}

pub fn shared_usb_camera() -> Arc<LinuxUsbCamera> {
    Arc::new(LinuxUsbCamera::new())
}
