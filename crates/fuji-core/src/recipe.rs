use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bytes::Exif;

/// Fujifilm film simulation recipe parsed from MakerNote (EXIF tag `0x927C`, "FUJIFILM").
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Recipe {
    pub film: String,
    pub grain: Option<String>,
    pub color_chrome: Option<String>,
    pub color_chrome_blue: Option<String>,
    pub white_balance: Option<String>,
    pub white_balance_shift: Option<String>,
    pub dynamic_range: Option<String>,
    pub d_range_priority: Option<String>,
    pub highlight: Option<String>,
    pub shadow: Option<String>,
    pub color: Option<String>,
    pub sharpness: Option<String>,
    pub noise_reduction: Option<String>,
    pub clarity: Option<String>,
    pub monochrome_tone: Option<String>,
}

impl Recipe {
    pub fn rows(&self) -> Vec<(&'static str, &str)> {
        let mut out = vec![("Film simulation", self.film.as_str())];
        let pairs: [(&'static str, &Option<String>); 14] = [
            ("Grain", &self.grain),
            ("Color chrome", &self.color_chrome),
            ("Color chrome FX blue", &self.color_chrome_blue),
            ("White balance", &self.white_balance),
            ("WB shift", &self.white_balance_shift),
            ("Dynamic range", &self.dynamic_range),
            ("D range priority", &self.d_range_priority),
            ("Highlight", &self.highlight),
            ("Shadow", &self.shadow),
            ("Color", &self.color),
            ("Monochrome tone", &self.monochrome_tone),
            ("Sharpness", &self.sharpness),
            ("High ISO NR", &self.noise_reduction),
            ("Clarity", &self.clarity),
        ];
        for (label, val) in pairs {
            if let Some(v) = val.as_deref() {
                out.push((label, v));
            }
        }
        out
    }

    /// One-line shareable signature: `"Classic Chrome · DR400 · Highlight −1 · ..."`.
    pub fn text(&self) -> String {
        self.rows()
            .into_iter()
            .map(|(k, v)| {
                if k == "Film simulation" {
                    v.to_string()
                } else {
                    format!("{k} {v}")
                }
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn signature(&self) -> String {
        self.text()
    }
}

/// Standard EXIF shot metadata (exposure, lens, camera, frame count).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotInfo {
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub aperture: Option<String>,
    pub shutter: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub exposure_bias: Option<String>,
    pub date: Option<String>,
    pub pixels: Option<String>,
    pub frame_count: Option<String>,
}

impl ShotInfo {
    pub fn rows(&self) -> Vec<(&'static str, &str)> {
        let pairs: [(&'static str, &Option<String>); 10] = [
            ("Camera", &self.camera),
            ("Lens", &self.lens),
            ("Aperture", &self.aperture),
            ("Shutter", &self.shutter),
            ("ISO", &self.iso),
            ("Focal length", &self.focal_length),
            ("Exposure", &self.exposure_bias),
            ("Taken", &self.date),
            ("Size", &self.pixels),
            ("Frame", &self.frame_count),
        ];
        pairs
            .into_iter()
            .filter_map(|(k, v)| v.as_deref().map(|s| (k, s)))
            .collect()
    }
}

#[derive(Debug, Default)]
pub struct MakerNote {
    pub values: HashMap<u16, i64>,
    pub pairs: HashMap<u16, (i64, i64)>,
}

pub struct RecipeReader;

impl RecipeReader {
    /// Reads recipe + shot info from a JPEG or Fujifilm `.RAF` file on disk (reads at most first 512 KB).
    pub fn read_file(path: &Path) -> (Option<Recipe>, ShotInfo) {
        let Ok(mut f) = File::open(path) else {
            return (None, ShotInfo::default());
        };
        let mut buf = vec![0u8; 512 * 1024];
        let Ok(n) = f.read(&mut buf) else {
            return (None, ShotInfo::default());
        };
        buf.truncate(n);
        Self::read_bytes(&buf)
    }

    /// Reads recipe + shot info from an in-memory JPEG or Fujifilm `.RAF` buffer.
    pub fn read_bytes(data: &[u8]) -> (Option<Recipe>, ShotInfo) {
        let Some(jpeg) = Exif::jpeg_slice(data) else {
            return (None, ShotInfo::default());
        };
        let mut shot = Self::parse_shot_info(jpeg);
        let Some(note) = Self::maker_note(jpeg) else {
            return (None, shot);
        };
        if let Some(&count) = note.values.get(&0x1438)
            && count > 0
        {
            shot.frame_count = Some(format!("#{}", count & 0x7fff));
        }
        (Self::recipe_from_note(&note), shot)
    }

    fn find_app1_tiff(jpeg: &[u8]) -> Option<&[u8]> {
        if jpeg.len() <= 4 || jpeg[0] != 0xff || jpeg[1] != 0xd8 {
            return None;
        }
        let mut i = 2usize;
        while i + 4 < jpeg.len() && jpeg[i] == 0xff {
            let marker = jpeg[i + 1];
            let length = ((jpeg[i + 2] as usize) << 8) | (jpeg[i + 3] as usize);
            if marker == 0xe1 && i + 10 < jpeg.len() && &jpeg[i + 4..i + 10] == b"Exif\0\0" {
                let end = (i + 2 + length).min(jpeg.len());
                return Some(&jpeg[i + 10..end]);
            }
            if marker == 0xda || length < 2 {
                break;
            }
            i += 2 + length;
        }
        None
    }

    /// Parse standard EXIF fields (Camera, Lens, Aperture, Shutter, ISO, Focal length, Exposure, Date)
    /// directly from the APP1 TIFF block without requiring an OS image framework.
    fn parse_shot_info(jpeg: &[u8]) -> ShotInfo {
        let mut info = ShotInfo::default();
        let Some(t) = Self::find_app1_tiff(jpeg) else {
            return info;
        };
        if t.len() <= 8 {
            return info;
        }
        let little = t[0] == 0x49;
        let u16_at = |o: usize| -> u16 {
            if o + 1 >= t.len() {
                return 0;
            }
            if little {
                u16::from_le_bytes([t[o], t[o + 1]])
            } else {
                u16::from_be_bytes([t[o], t[o + 1]])
            }
        };
        let u32_at = |o: usize| -> u32 {
            if o + 3 >= t.len() {
                return 0;
            }
            if little {
                u32::from_le_bytes([t[o], t[o + 1], t[o + 2], t[o + 3]])
            } else {
                u32::from_be_bytes([t[o], t[o + 1], t[o + 2], t[o + 3]])
            }
        };
        let read_ascii = |offset: usize, count: usize| -> Option<String> {
            if offset >= t.len() {
                return None;
            }
            let slice = &t[offset..offset.saturating_add(count).min(t.len())];
            let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
            let s = String::from_utf8_lossy(&slice[..end]).trim().to_string();
            if s.is_empty() { None } else { Some(s) }
        };
        let read_urational = |offset: usize| -> Option<f64> {
            if offset + 8 > t.len() {
                return None;
            }
            let num = u32_at(offset) as f64;
            let den = u32_at(offset + 4) as f64;
            if den == 0.0 { None } else { Some(num / den) }
        };
        let read_srational = |offset: usize| -> Option<f64> {
            if offset + 8 > t.len() {
                return None;
            }
            let num = u32_at(offset) as i32 as f64;
            let den = u32_at(offset + 4) as i32 as f64;
            if den == 0.0 { None } else { Some(num / den) }
        };

        let ifd0 = u32_at(4) as usize;
        let mut exif_ifd = None;
        if ifd0 + 2 <= t.len() {
            let n = u16_at(ifd0) as usize;
            for k in 0..n {
                let e = ifd0 + 2 + k * 12;
                if e + 12 > t.len() {
                    break;
                }
                let tag = u16_at(e);
                let count = u32_at(e + 4) as usize;
                let val_off = u32_at(e + 8) as usize;
                match tag {
                    0x0110 => {
                        let off = if count <= 4 { e + 8 } else { val_off };
                        info.camera = read_ascii(off, count);
                    }
                    0x8769 => exif_ifd = Some(val_off),
                    _ => {}
                }
            }
        }

        if let Some(exif) = exif_ifd
            && exif + 2 <= t.len()
        {
            let n = u16_at(exif) as usize;
            let mut px_w = None;
            let mut px_h = None;
            for k in 0..n {
                let e = exif + 2 + k * 12;
                if e + 12 > t.len() {
                    break;
                }
                let tag = u16_at(e);
                let typ = u16_at(e + 2);
                let count = u32_at(e + 4) as usize;
                let val_off = u32_at(e + 8) as usize;
                match tag {
                    0x829a => {
                        if let Some(s) = read_urational(val_off)
                            && s > 0.0
                        {
                            info.shutter = Some(if s >= 1.0 {
                                format!("{} s", trim_float(s))
                            } else {
                                format!("1/{} s", (1.0 / s).round() as u64)
                            });
                        }
                    }
                    0x829d => {
                        if let Some(f) = read_urational(val_off) {
                            info.aperture = Some(format!("f/{}", trim_float(f)));
                        }
                    }
                    0x8827 => {
                        let iso = u16_at(e + 8);
                        if iso > 0 {
                            info.iso = Some(iso.to_string());
                        }
                    }
                    0x9003 => {
                        let off = if count <= 4 { e + 8 } else { val_off };
                        info.date = read_ascii(off, count);
                    }
                    0x9204 => {
                        if let Some(ev) = read_srational(val_off) {
                            info.exposure_bias = Some(if ev.abs() < 0.05 {
                                "±0 EV".into()
                            } else {
                                format!("{ev:+.1} EV")
                            });
                        }
                    }
                    0x920a => {
                        if let Some(mm) = read_urational(val_off) {
                            info.focal_length = Some(format!("{} mm", trim_float(mm)));
                        }
                    }
                    0xa002 => {
                        px_w = Some(if typ == 3 { u16_at(e + 8) as u32 } else { u32_at(e + 8) });
                    }
                    0xa003 => {
                        px_h = Some(if typ == 3 { u16_at(e + 8) as u32 } else { u32_at(e + 8) });
                    }
                    0xa434 => {
                        let off = if count <= 4 { e + 8 } else { val_off };
                        info.lens = read_ascii(off, count);
                    }
                    _ => {}
                }
            }
            if let (Some(w), Some(h)) = (px_w, px_h)
                && w > 0
                && h > 0
            {
                info.pixels = Some(format!("{w} × {h}"));
            }
        }
        info
    }

    pub fn maker_note(jpeg: &[u8]) -> Option<MakerNote> {
        let t = Self::find_app1_tiff(jpeg)?;
        if t.len() <= 8 {
            return None;
        }
        let little = t[0] == 0x49;
        let u16_at = |o: usize| -> usize {
            if o + 1 >= t.len() {
                return 0;
            }
            if little {
                u16::from_le_bytes([t[o], t[o + 1]]) as usize
            } else {
                u16::from_be_bytes([t[o], t[o + 1]]) as usize
            }
        };
        let u32_at = |o: usize| -> usize {
            if o + 3 >= t.len() {
                return 0;
            }
            if little {
                u32::from_le_bytes([t[o], t[o + 1], t[o + 2], t[o + 3]]) as usize
            } else {
                u32::from_be_bytes([t[o], t[o + 1], t[o + 2], t[o + 3]]) as usize
            }
        };
        let find = |ifd: usize, target: usize| -> Option<(usize, usize)> {
            let n = u16_at(ifd);
            for k in 0..n {
                let e = ifd + 2 + k * 12;
                if e + 12 > t.len() {
                    break;
                }
                if u16_at(e) == target {
                    return Some((u32_at(e + 4), u32_at(e + 8)));
                }
            }
            None
        };

        let (_, exif_off) = find(u32_at(4), 0x8769)?;
        let (note_count, note_off) = find(exif_off, 0x927c)?;
        if note_off + 12 >= t.len() || &t[note_off..note_off + 8] != b"FUJIFILM" {
            return None;
        }
        let m = &t[note_off..note_off.saturating_add(note_count).min(t.len())];
        let l16 = |o: usize| -> usize {
            if o + 1 < m.len() {
                u16::from_le_bytes([m[o], m[o + 1]]) as usize
            } else {
                0
            }
        };
        let l32 = |o: usize| -> usize {
            if o + 3 < m.len() {
                u32::from_le_bytes([m[o], m[o + 1], m[o + 2], m[o + 3]]) as usize
            } else {
                0
            }
        };
        let s32 = |v: usize| -> i64 { (v as u32) as i32 as i64 };

        let ifd = l32(8);
        let count = l16(ifd);
        if count == 0 || count >= 512 {
            return None;
        }
        let mut result = MakerNote::default();
        for k in 0..count {
            let e = ifd + 2 + k * 12;
            if e + 12 > m.len() {
                break;
            }
            let tag = l16(e) as u16;
            let typ = l16(e + 2);
            let n = l32(e + 4);
            let size: usize = match typ {
                1 | 7 => 1,
                3 | 8 => 2,
                4 | 9 => 4,
                _ => 0,
            };
            if size == 0 {
                continue;
            }
            let at = if size.saturating_mul(n) <= 4 {
                e + 8
            } else {
                l32(e + 8)
            };
            match typ {
                1 | 7 => {
                    result.values.insert(tag, m.get(at).copied().unwrap_or(0) as i64);
                }
                3 => {
                    result.values.insert(tag, l16(at) as i64);
                }
                8 => {
                    result.values.insert(tag, (l16(at) as u16 as i16) as i64);
                }
                4 => {
                    result.values.insert(tag, l32(at) as i64);
                }
                9 => {
                    let first = s32(l32(at));
                    result.values.insert(tag, first);
                    if n >= 2 {
                        result.pairs.insert(tag, (first, s32(l32(at + 4))));
                    }
                }
                _ => {}
            }
        }
        Some(result)
    }

    pub fn recipe_from_note(note: &MakerNote) -> Option<Recipe> {
        let v = &note.values;
        let saturation = v.get(&0x1003).copied();
        let mono_name = |s: i64| -> Option<&'static str> {
            match s {
                0x300 => Some("Monochrome"),
                0x301 => Some("Monochrome + R"),
                0x302 => Some("Monochrome + Ye"),
                0x303 => Some("Monochrome + G"),
                0x310 => Some("Sepia"),
                0x500 => Some("Acros"),
                0x501 => Some("Acros + R"),
                0x502 => Some("Acros + Ye"),
                0x503 => Some("Acros + G"),
                _ => None,
            }
        };
        let film = if let Some(s) = saturation
            && let Some(m) = mono_name(s)
        {
            m.to_string()
        } else if let Some(&f) = v.get(&0x1401) {
            match f {
                0x0 => "Provia / Standard".into(),
                0x100 => "Studio Portrait".into(),
                0x110 | 0x300 => "Studio Portrait Ex".into(),
                0x120 => "Astia / Soft".into(),
                0x130 => "Studio Portrait Sharp".into(),
                0x200 => "Velvia / Vivid".into(),
                0x400 => "Velvia".into(),
                0x500 => "Pro Neg. Std".into(),
                0x501 => "Pro Neg. Hi".into(),
                0x600 => "Classic Chrome".into(),
                0x700 => "Eterna / Cinema".into(),
                0x800 => "Classic Neg.".into(),
                0x900 => "Eterna Bleach Bypass".into(),
                0xa00 => "Nostalgic Neg.".into(),
                0xb00 => "Reala Ace".into(),
                other => format!("Film 0x{other:X}"),
            }
        } else {
            return None;
        };

        let strength = |val: i64| -> Option<&'static str> {
            match val {
                0 => Some("Off"),
                32 => Some("Weak"),
                64 => Some("Strong"),
                _ => None,
            }
        };

        let grain = v.get(&0x1047).map(|&rough| {
            if rough == 0 {
                "Off".into()
            } else {
                let size = match v.get(&0x104c).copied().unwrap_or(0) {
                    16 => " Small",
                    32 => " Large",
                    _ => "",
                };
                format!("{}{size}", strength(rough).unwrap_or(&rough.to_string()))
            }
        });

        let color_chrome = v.get(&0x1048).and_then(|&x| strength(x)).map(str::to_string);
        let color_chrome_blue = v.get(&0x104e).and_then(|&x| strength(x)).map(str::to_string);

        let white_balance = v.get(&0x1002).map(|&wb| match wb {
            0x0 => "Auto".into(),
            0x1 => "Auto White Priority".into(),
            0x2 => "Auto Ambience Priority".into(),
            0x100 => "Daylight".into(),
            0x200 => "Shade".into(),
            0x300 => "Fluorescent 1".into(),
            0x301 => "Fluorescent 2".into(),
            0x302 => "Fluorescent 3".into(),
            0x303 => "Fluorescent 4".into(),
            0x304 => "Fluorescent 5".into(),
            0x400 => "Incandescent".into(),
            0x500 => "Flash".into(),
            0x600 => "Underwater".into(),
            0xf00 => "Custom 1".into(),
            0xf01 => "Custom 2".into(),
            0xf02 => "Custom 3".into(),
            0xff0 => {
                if let Some(&k) = v.get(&0x1005) {
                    format!("{k} K")
                } else {
                    "Kelvin".into()
                }
            }
            other => format!("0x{other:X}"),
        });

        let white_balance_shift = note
            .pairs
            .get(&0x100a)
            .map(|&(r, b)| format!("R {}, B {}", signed(r / 20), signed(b / 20)));

        let dynamic_range = if let Some(&dev) = v.get(&0x1403)
            && matches!(dev, 100 | 200 | 400)
        {
            let prefix = if v.get(&0x1402).copied() == Some(0) {
                "Auto · "
            } else {
                ""
            };
            Some(format!("{prefix}DR{dev}"))
        } else if v.get(&0x1402).copied() == Some(0) {
            Some("Auto".into())
        } else {
            None
        };

        let d_range_priority = match v.get(&0x1443).copied() {
            Some(1) => Some(
                match v.get(&0x1445).copied().unwrap_or(0) {
                    1 => "Weak",
                    2 => "Strong",
                    _ => "On",
                }
                .into(),
            ),
            Some(0) if v.contains_key(&0x1444) => Some("Auto".into()),
            _ => None,
        };

        let highlight = v.get(&0x1041).map(|&x| tone(x));
        let shadow = v.get(&0x1040).map(|&x| tone(x));

        let color = saturation.and_then(|s| {
            if mono_name(s).is_some() {
                return None;
            }
            match s {
                0x0 => Some("0"),
                0x80 => Some("+1"),
                0x100 => Some("+2"),
                0xc0 => Some("+3"),
                0xe0 => Some("+4"),
                0x180 => Some("−1"),
                0x400 => Some("−2"),
                0x4c0 => Some("−3"),
                0x4e0 => Some("−4"),
                _ => None,
            }
            .map(str::to_string)
        });

        let monochrome_tone = if saturation.and_then(mono_name).is_some()
            && let Some(&warm) = v.get(&0x1049)
        {
            let mg = v.get(&0x104b).copied().unwrap_or(0);
            Some(format!("WC {}, MG {}", signed(warm), signed(mg)))
        } else {
            None
        };

        let sharpness = v.get(&0x1001).and_then(|&x| {
            match x {
                0x0 => Some("−4"),
                0x1 => Some("−3"),
                0x2 => Some("−2"),
                0x82 => Some("−1"),
                0x3 => Some("0"),
                0x84 => Some("+1"),
                0x4 => Some("+2"),
                0x5 => Some("+3"),
                0x6 => Some("+4"),
                _ => None,
            }
            .map(str::to_string)
        });

        let noise_reduction = v.get(&0x100e).and_then(|&x| {
            match x {
                0x0 => Some("0"),
                0x180 => Some("+1"),
                0x100 => Some("+2"),
                0x1c0 => Some("+3"),
                0x1e0 => Some("+4"),
                0x280 => Some("−1"),
                0x200 => Some("−2"),
                0x2c0 => Some("−3"),
                0x2e0 => Some("−4"),
                _ => None,
            }
            .map(str::to_string)
        });

        let clarity = v.get(&0x100f).map(|&x| signed(x / 1000));

        Some(Recipe {
            film,
            grain,
            color_chrome,
            color_chrome_blue,
            white_balance,
            white_balance_shift,
            dynamic_range,
            d_range_priority,
            highlight,
            shadow,
            color,
            sharpness,
            noise_reduction,
            clarity,
            monochrome_tone,
        })
    }
}

fn tone(raw: i64) -> String {
    let val = (-raw as f64) / 16.0;
    if (val - val.round()).abs() < 1e-9 {
        signed(val.round() as i64)
    } else {
        format!("{val:+.1}").replace('-', "−")
    }
}

fn signed(v: i64) -> String {
    if v > 0 {
        format!("+{v}")
    } else if v < 0 {
        format!("−{}", -v)
    } else {
        "0".into()
    }
}

fn trim_float(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
