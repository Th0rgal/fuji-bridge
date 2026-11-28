use serde::{Deserialize, Serialize};

/// Fujifilm PTP/IP & USB PTP protocol constants, opcodes, properties, and response codes.
pub struct Fuji;

impl Fuji {
    pub const CAMERA_HOST: &'static str = "192.168.0.1";
    pub const PORT: u16 = 55740;
    pub const VERSION: u32 = 0x8f53_e4f2;
    pub const PARTIAL_MAX: usize = 0x0010_0000; // 1 MiB
    /// Largest window the speed test tries.
    pub const WINDOW_MAX: usize = 0x0080_0000; // 8 MiB
    pub const STALL_BYTES: usize = 64 * 1024;
    pub const LIED_SIZE: usize = 102_400;

    /// Fujifilm USB Vendor ID.
    pub const USB_VENDOR_ID: u16 = 0x04cb;
    /// USB Still Image (PTP) interface class.
    pub const USB_CLASS_STILL_IMAGE: u8 = 0x06;
    /// Standard Fujifilm RAF file header magic (16 bytes).
    pub const RAF_MAGIC: &'static [u8; 16] = b"FUJIFILMCCD-RAW ";

    pub const GET_DEVICE_INFO: u16 = 0x1001;
    pub const OPEN_SESSION: u16 = 0x1002;
    pub const CLOSE_SESSION: u16 = 0x1003;
    pub const GET_OBJECT_HANDLES: u16 = 0x1007;
    pub const GET_OBJECT_INFO: u16 = 0x1008;
    pub const GET_THUMB: u16 = 0x100a;
    pub const DELETE_OBJECT: u16 = 0x100b;
    pub const GET_PROP: u16 = 0x1015;
    pub const SET_PROP: u16 = 0x1016;
    pub const GET_PARTIAL: u16 = 0x101b;

    /// MTP GetObjectPropValue.
    pub const GET_OBJECT_PROP_VALUE: u16 = 0x9803;
    pub const OBJECT_SIZE: u32 = 0xdc04;
    pub const OBJECT_FILE_NAME: u32 = 0xdc07;
    pub const DATE_CREATED: u32 = 0xdc08;
    /// Compressed object size (used by XApp while resizing).
    pub const COMPRESSED_OBJECT_SIZE: u32 = 0xd802;

    pub const OK: u16 = 0x2001;
    pub const INVALID_OBJECT: u16 = 0x2009;
    pub const OPERATION_NOT_SUPPORTED: u16 = 0x2005;
    pub const DEVICE_PROP_NOT_SUPPORTED: u16 = 0x200a;
    pub const STORE_READ_ONLY: u16 = 0x200d;
    pub const PARTIAL_DELETION: u16 = 0x200e;
    pub const OBJECT_WRITE_PROTECTED: u16 = 0x200f;
    pub const SESSION_ALREADY_OPEN: u16 = 0x201e;

    pub const fn okay(rc: u16) -> bool {
        rc == Self::OK || rc == Self::SESSION_ALREADY_OPEN
    }

    pub const GET_EXTENSION_INFO: u16 = 0x9054;
    pub const GET_EXTENSION_THUMB: u16 = 0x9055;
    pub const GET_FOLDERS: u16 = 0x9050;
    pub const GET_DATES: u16 = 0x9053;

    /// Standard PTP BatteryLevel: 1..=3 on Fujifilm bodies.
    pub const BATTERY_LEVEL: u32 = 0x5001;
    /// Fujifilm finer battery level: 6..=11 (five-bar icon).
    pub const BATTERY_MULTI: u32 = 0xd242;
    pub const CAMERA_STATE: u32 = 0xdf00;
    pub const CLIENT_STATE: u32 = 0xdf01;
    pub const EVENTS: u32 = 0xd212;
    pub const OBJECT_COUNT: u32 = 0xd222;
    pub const IMAGE_GET_VERSION: u32 = 0xdf21;
    pub const OBJECT_VERSION: u32 = 0xdf22;
    pub const REMOTE_VERSION: u32 = 0xdf24;
    pub const REMOTE_OBJECT_VERSION: u32 = 0xdf25;
    pub const REMOTE_PHOTO_VIEW: u32 = 0xdf28;
    /// XApp ImageForceCompression: 2 original, 1 resized, 0 idle.
    pub const COMPRESS_SMALL: u32 = 0xd226;
    /// XApp ImageCompressionRealInfo: 1 makes ObjectInfo report real size.
    pub const CORRECT_SIZE: u32 = 0xd227;
    pub const UNKNOWN_D22B: u32 = 0xd22b;
    /// XApp ObjectCompressionSetting: 1 = S, 0 = XS.
    pub const RESIZE_RATE: u32 = 0xd22e;
    pub const IMPORT_COUNT: u32 = 0xd620;
    pub const IMPORT_HANDLES: u32 = 0xd621;
}

/// Little-endian helpers over byte slices.
pub mod le {
    #[inline]
    pub fn u16_at(data: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes([data[offset], data[offset + 1]])
    }

    #[inline]
    pub fn u32_at(data: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ])
    }

    #[inline]
    pub fn put16(data: &mut [u8], offset: usize, value: u16) {
        data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    #[inline]
    pub fn put32(data: &mut [u8], offset: usize, value: u32) {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[inline]
    pub fn data16(value: u16) -> Vec<u8> {
        value.to_le_bytes().to_vec()
    }

    #[inline]
    pub fn data32(value: u32) -> Vec<u8> {
        value.to_le_bytes().to_vec()
    }
}

/// A PTP string: a count byte (UTF-16 code units including closing NUL), then UTF-16LE.
pub struct PtpString;

impl PtpString {
    pub fn decode(data: &[u8]) -> Option<String> {
        let count = *data.first()? as usize;
        if count == 0 {
            return None;
        }
        let mut units = Vec::with_capacity(count);
        let mut cursor = 1usize;
        for _ in 0..count {
            if cursor + 1 >= data.len() {
                break;
            }
            let unit = le::u16_at(data, cursor);
            cursor += 2;
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        let text = String::from_utf16_lossy(&units);
        if text.is_empty() { None } else { Some(text) }
    }

    pub fn encode(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut out = Vec::with_capacity(1 + (units.len() + 1) * 2);
        out.push((units.len() + 1).min(255) as u8);
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}

/// Wire packet builders & parsers for Fuji PTP/IP and USB PTP containers.
pub struct Packets;

impl Packets {
    /// Fujifilm 82-byte Wi-Fi init command (version `0x8f53e4f2` before the GUID).
    pub fn init_command(name: &str) -> Vec<u8> {
        let mut data = vec![0u8; 82];
        le::put32(&mut data, 0, 0x52);
        le::put32(&mut data, 4, 1);
        le::put32(&mut data, 8, Fuji::VERSION);
        le::put32(&mut data, 12, 0x5d48_a5ad);
        le::put32(&mut data, 16, 0x0b7f_b287);
        le::put32(&mut data, 20, 0xd0de_d5d3);
        le::put32(&mut data, 24, 0);
        let mut offset = 28usize;
        for unit in name.encode_utf16() {
            if offset + 4 > data.len() {
                break;
            }
            le::put16(&mut data, offset, unit);
            offset += 2;
        }
        data
    }

    pub fn command(code: u16, tid: u32, params: &[u32]) -> Vec<u8> {
        let len = 12 + params.len() * 4;
        let mut data = vec![0u8; len];
        le::put32(&mut data, 0, len as u32);
        le::put16(&mut data, 4, 1);
        le::put16(&mut data, 6, code);
        le::put32(&mut data, 8, tid);
        for (i, &p) in params.iter().enumerate() {
            le::put32(&mut data, 12 + i * 4, p);
        }
        data
    }

    pub fn data_phase(code: u16, tid: u32, payload: &[u8]) -> Vec<u8> {
        let len = 12 + payload.len();
        let mut data = vec![0u8; len];
        le::put32(&mut data, 0, len as u32);
        le::put16(&mut data, 4, 2);
        le::put16(&mut data, 6, code);
        le::put32(&mut data, 8, tid);
        data[12..].copy_from_slice(payload);
        data
    }

    pub fn response(_code: u16, tid: u32, rc: u16) -> Vec<u8> {
        let mut data = vec![0u8; 12];
        le::put32(&mut data, 0, 12);
        le::put16(&mut data, 4, 3);
        le::put16(&mut data, 6, rc);
        le::put32(&mut data, 8, tid);
        data
    }

    pub fn hex(data: &[u8], limit: usize) -> String {
        data.iter()
            .take(limit)
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[inline]
    pub fn ptp_type(data: &[u8]) -> u16 {
        if data.len() >= 6 {
            le::u16_at(data, 4)
        } else {
            0
        }
    }

    #[inline]
    pub fn ptp_code(data: &[u8]) -> u16 {
        if data.len() >= 8 {
            le::u16_at(data, 6)
        } else {
            0
        }
    }

    #[inline]
    pub fn ptp_tid(data: &[u8]) -> u32 {
        if data.len() >= 12 {
            le::u32_at(data, 8)
        } else {
            0
        }
    }

    #[inline]
    pub fn payload(data: &[u8]) -> &[u8] {
        if data.len() > 12 { &data[12..] } else { &[] }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardFrame {
    pub handle: u32,
    pub name: String,
    pub bytes: usize,
    pub recipe: String,
}

pub struct Catalog;

impl Catalog {
    pub fn roll() -> Vec<CardFrame> {
        vec![
            CardFrame {
                handle: 1,
                name: "DSCF4418.JPG".into(),
                bytes: 2_400_000,
                recipe: "Nostalgic Neg".into(),
            },
            CardFrame {
                handle: 2,
                name: "DSCF4422.JPG".into(),
                bytes: 1_150_000,
                recipe: "Classic Chrome".into(),
            },
            CardFrame {
                handle: 3,
                name: "DSCF4430.JPG".into(),
                bytes: 3_200_000,
                recipe: "Acros+Ye".into(),
            },
            CardFrame {
                handle: 4,
                name: "DSCF4436.JPG".into(),
                bytes: 1_800_000,
                recipe: "Velvia".into(),
            },
            CardFrame {
                handle: 5,
                name: "DSCF4441.JPG".into(),
                bytes: 980_000,
                recipe: "Classic Neg".into(),
            },
            CardFrame {
                handle: 6,
                name: "DSCF4448.JPG".into(),
                bytes: 2_050_000,
                recipe: "Reala Ace".into(),
            },
        ]
    }
}

/// Packed `PtpFujiEvents`: u16 count, then {u16 code, u32 value}.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FujiEventItem {
    pub code: u16,
    pub value: u32,
}

pub struct FujiEvents;

impl FujiEvents {
    pub fn parse(data: &[u8]) -> Vec<FujiEventItem> {
        if data.len() < 2 {
            return Vec::new();
        }
        let count = le::u16_at(data, 0) as usize;
        let mut items = Vec::with_capacity(count.min(64));
        let mut offset = 2usize;
        for _ in 0..count {
            if offset + 6 > data.len() {
                break;
            }
            items.push(FujiEventItem {
                code: le::u16_at(data, offset),
                value: le::u32_at(data, offset + 2),
            });
            offset += 6;
        }
        items
    }

    pub fn value(data: &[u8], prop: u32) -> Option<u32> {
        let code = (prop & 0xffff) as u16;
        Self::parse(data)
            .into_iter()
            .find(|i| i.code == code)
            .map(|i| i.value)
    }
}

/// Device-prop u32 array: u32 count followed by `count` u32 values.
pub struct FujiArray;

impl FujiArray {
    pub fn handles(data: &[u8]) -> Vec<u32> {
        if data.len() < 4 {
            return Vec::new();
        }
        let count = le::u32_at(data, 0) as usize;
        if count == 0 || count > 20_000 || data.len() < 4 + count * 4 {
            return Vec::new();
        }
        (0..count).map(|i| le::u32_at(data, 4 + i * 4)).collect()
    }

    pub fn encode(values: &[u32]) -> Vec<u8> {
        let mut out = vec![0u8; 4 + values.len() * 4];
        le::put32(&mut out, 0, values.len() as u32);
        for (i, &v) in values.iter().enumerate() {
            le::put32(&mut out, 4 + i * 4, v);
        }
        out
    }
}

/// ObjectInfo parsers for Fuji Wi-Fi (compressed_size at unaligned offset 13) and USB PTP (size at offset 8).
pub struct ObjectInfo;

impl ObjectInfo {
    pub const SIZE_OFFSET: usize = 13;
    pub const NAME_OFFSET: usize = 52;

    pub fn payload(name: &str, bytes: usize, max_partial: usize) -> Vec<u8> {
        let mut data = vec![0u8; 208];
        le::put32(&mut data, 8, max_partial as u32);
        le::put32(&mut data, Self::SIZE_OFFSET, bytes as u32);
        Self::write_string(&mut data, Self::NAME_OFFSET, name);
        data
    }

    /// USB PTP ObjectInfo: ObjectFormat u16 at offset 4; 0x3001 is an association (folder).
    pub fn is_folder(data: &[u8]) -> bool {
        data.len() >= 6 && le::u16_at(data, 4) == 0x3001
    }

    /// USB PTP ObjectInfo: ObjectCompressedSize aligned u32 at offset 8.
    pub fn standard_size(data: &[u8]) -> Option<usize> {
        if data.len() < 12 {
            return None;
        }
        Some(le::u32_at(data, 8) as usize)
    }

    /// Fuji Wi-Fi ObjectInfo: compressed_size unaligned u32 at offset 13.
    pub fn compressed_size(data: &[u8]) -> Option<usize> {
        if data.len() < Self::SIZE_OFFSET + 4 {
            return None;
        }
        Some(le::u32_at(data, Self::SIZE_OFFSET) as usize)
    }

    /// Filename PTP string starting at offset 52.
    pub fn filename(data: &[u8]) -> Option<String> {
        if data.len() <= Self::NAME_OFFSET {
            return None;
        }
        let length = data[Self::NAME_OFFSET] as usize;
        if length == 0 {
            return None;
        }
        let mut raw = Vec::with_capacity(length.min(63));
        let mut cursor = Self::NAME_OFFSET + 1;
        let mut left = length;
        while left > 0 && cursor + 1 < data.len() && raw.len() < 63 {
            let unit = le::u16_at(data, cursor);
            cursor += 2;
            left -= 1;
            if unit == 0 {
                break;
            }
            if !(32..=126).contains(&unit) {
                continue;
            }
            raw.push((unit & 0xff) as u8);
        }
        if raw.is_empty() {
            None
        } else {
            String::from_utf8(raw).ok()
        }
    }

    /// Capture date PTP string immediately after filename ("20260924T195324").
    pub fn capture_date(data: &[u8]) -> Option<String> {
        if data.len() <= Self::NAME_OFFSET {
            return None;
        }
        let skip = 1 + (data[Self::NAME_OFFSET] as usize) * 2;
        let offset = Self::NAME_OFFSET + skip;
        if offset >= data.len() {
            return None;
        }
        let count = data[offset] as usize;
        let mut units = Vec::with_capacity(count);
        let mut cursor = offset + 1;
        for _ in 0..count {
            if cursor + 1 >= data.len() {
                break;
            }
            let unit = le::u16_at(data, cursor);
            cursor += 2;
            if unit != 0 {
                units.push(unit);
            }
        }
        let text = String::from_utf16_lossy(&units);
        if text.len() >= 15 && text.as_bytes()[0].is_ascii_digit() {
            Some(text)
        } else {
            None
        }
    }

    fn write_string(data: &mut [u8], offset: usize, name: &str) {
        let units: Vec<u16> = name.encode_utf16().take(31).collect();
        if offset >= data.len() {
            return;
        }
        data[offset] = (units.len() + 1) as u8;
        let mut cursor = offset + 1;
        for unit in units {
            if cursor + 2 > data.len() {
                return;
            }
            le::put16(data, cursor, unit);
            cursor += 2;
        }
        if cursor + 2 <= data.len() {
            le::put16(data, cursor, 0);
        }
    }
}

/// PTP DeviceInfo summary (maker, model, firmware).
pub struct DeviceDescription;

impl DeviceDescription {
    pub fn parse(data: &[u8]) -> String {
        let mut offset = 8usize;
        let read_str = |off: &mut usize| -> String {
            if *off >= data.len() {
                return String::new();
            }
            let count = data[*off] as usize;
            *off += 1;
            let mut units = Vec::with_capacity(count);
            for _ in 0..count {
                if *off + 1 >= data.len() {
                    break;
                }
                let unit = le::u16_at(data, *off);
                *off += 2;
                if unit != 0 {
                    units.push(unit);
                }
            }
            String::from_utf16_lossy(&units)
        };
        let skip_array = |off: &mut usize, width: usize| {
            if *off + 4 > data.len() {
                *off = data.len();
                return;
            }
            let n = le::u32_at(data, *off) as usize;
            *off = (*off + 4).saturating_add(n.saturating_mul(width));
        };
        let _ = read_str(&mut offset);
        offset = offset.saturating_add(2);
        for _ in 0..5 {
            skip_array(&mut offset, 2);
        }
        let maker = read_str(&mut offset);
        let model = read_str(&mut offset);
        let version = read_str(&mut offset);
        let mut parts = Vec::new();
        if !maker.is_empty() {
            parts.push(maker);
        }
        if !model.is_empty() {
            parts.push(model);
        }
        if !version.is_empty() {
            parts.push(format!("firmware {version}"));
        }
        parts.join(" ")
    }
}

/// Minimal EXIF orientation extractor for both JPEG and Fujifilm RAF file heads.
pub struct Exif;

impl Exif {
    /// Extract EXIF orientation (tag 0x0112, 1..=8) from a JPEG or RAF head buffer.
    pub fn orientation(data: &[u8]) -> Option<u16> {
        let jpeg = Self::jpeg_slice(data)?;
        if jpeg.len() <= 20 || jpeg[0] != 0xff || jpeg[1] != 0xd8 {
            return None;
        }
        let mut i = 2usize;
        while i + 4 < jpeg.len() && jpeg[i] == 0xff {
            let marker = jpeg[i + 1];
            let length = ((jpeg[i + 2] as usize) << 8) | (jpeg[i + 3] as usize);
            if marker == 0xe1 && i + 10 < jpeg.len() && &jpeg[i + 4..i + 10] == b"Exif\0\0" {
                return Self::tiff_orientation(jpeg, i + 10);
            }
            if marker == 0xda {
                return None;
            }
            if length < 2 {
                return None;
            }
            i += 2 + length;
        }
        None
    }

    /// Return the embedded JPEG slice if `data` is a Fujifilm RAF, or `data` directly if JPEG.
    pub fn jpeg_slice(data: &[u8]) -> Option<&[u8]> {
        if data.len() >= 2 && data[0] == 0xff && data[1] == 0xd8 {
            return Some(data);
        }
        if data.len() >= 92 && &data[..16] == Fuji::RAF_MAGIC {
            let jpeg_offset = u32::from_be_bytes([data[84], data[85], data[86], data[87]]) as usize;
            let jpeg_len = u32::from_be_bytes([data[88], data[89], data[90], data[91]]) as usize;
            if jpeg_offset < data.len() {
                let end = if jpeg_len > 0 {
                    jpeg_offset.saturating_add(jpeg_len).min(data.len())
                } else {
                    data.len()
                };
                return Some(&data[jpeg_offset..end]);
            }
        }
        None
    }

    fn tiff_orientation(d: &[u8], base: usize) -> Option<u16> {
        if base + 8 > d.len() {
            return None;
        }
        let little = d[base] == 0x49;
        let read16 = |at: usize| -> Option<u16> {
            if at + 1 >= d.len() {
                return None;
            }
            Some(if little {
                u16::from_le_bytes([d[at], d[at + 1]])
            } else {
                u16::from_be_bytes([d[at], d[at + 1]])
            })
        };
        let read32 = |at: usize| -> Option<usize> {
            let a = read16(at)? as usize;
            let b = read16(at + 2)? as usize;
            Some(if little { a | (b << 16) } else { (a << 16) | b })
        };
        let ifd = read32(base + 4)?;
        let count = read16(base + ifd)? as usize;
        for entry in 0..count {
            let at = base + ifd + 2 + entry * 12;
            let tag = read16(at)?;
            if tag == 0x0112 {
                let value = read16(at + 8)?;
                if (1..=8).contains(&value) {
                    return Some(value);
                }
            }
        }
        None
    }
}

pub struct ByteFormat;

impl ByteFormat {
    pub fn string(bytes: usize) -> String {
        if bytes >= 1_048_576 {
            let mb = bytes as f64 / 1_048_576.0;
            if mb >= 10.0 {
                format!("{mb:.0} MB")
            } else {
                format!("{mb:.1} MB")
            }
        } else if bytes >= 1024 {
            format!("{} KB", bytes / 1024)
        } else {
            format!("{bytes} B")
        }
    }

    pub fn rate(bytes: f64, ms: f64) -> String {
        if ms <= 0.0 {
            return "-".into();
        }
        let per_sec = bytes / (ms / 1000.0);
        format!("{:.2} MB/s", per_sec / 1_048_576.0)
    }
}
