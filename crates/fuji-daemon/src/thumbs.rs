use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use fuji_core::Exif;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Path to the cached RGBA8 raw buffer (`width * height * 4` bytes) for zero-overhead `lean-ui` upload.
    pub rgba_path: PathBuf,
    pub aspect_ratio: f32,
}

/// Decodes JPEG or Fujifilm `.RAF` (embedded preview JPEG) into oriented RGBA8 buffers cached on disk
/// (in `$XDG_CACHE_HOME/fuji-bridge/rgba`) so `FujiDesktop` (`lean-ui`) can load them directly into
/// `LeanUI` textures without blocking its UI thread.
pub struct ThumbStore {
    rgba_dir: PathBuf,
}

impl ThumbStore {
    pub fn new(cache_dir: &Path) -> Self {
        let rgba_dir = cache_dir.join("rgba");
        let _ = fs::create_dir_all(&rgba_dir);
        Self { rgba_dir }
    }

    /// Decode raw JPEG bytes (e.g. a camera PTP thumbnail) into a cached RGBA8 file.
    pub fn decode_bytes_to_rgba(
        &self,
        cache_key: &str,
        jpeg_bytes: &[u8],
        orientation: u16,
        max_edge: u32,
    ) -> Result<DecodedImage, String> {
        let out_path = self.rgba_dir.join(format!("{cache_key}.{max_edge}.rgba"));
        let meta_path = self.rgba_dir.join(format!("{cache_key}.{max_edge}.meta"));
        if let Some(cached) = self.read_cached(&out_path, &meta_path, jpeg_bytes.len() as u64) {
            return Ok(cached);
        }
        let img = image::load_from_memory(jpeg_bytes).map_err(|e| e.to_string())?;
        let orient = if orientation == 0 {
            Exif::orientation(jpeg_bytes).unwrap_or(1)
        } else {
            orientation
        };
        self.write_rgba(img, orient, max_edge, &out_path, &meta_path, jpeg_bytes.len() as u64)
    }

    pub fn decode_to_rgba(
        &self,
        source: &Path,
        max_edge: u32,
    ) -> Result<DecodedImage, String> {
        let key = source
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo");
        let out_path = self.rgba_dir.join(format!("{key}.{max_edge}.rgba"));
        let meta_path = self.rgba_dir.join(format!("{key}.{max_edge}.meta"));
        let src_len = fs::metadata(source).map(|m| m.len()).unwrap_or(0);
        if src_len > 0
            && let Some(cached) = self.read_cached(&out_path, &meta_path, src_len)
        {
            return Ok(cached);
        }

        let raw = fs::read(source).map_err(|e| e.to_string())?;
        let orientation = Exif::orientation(&raw).unwrap_or(1);
        let jpeg = Exif::jpeg_slice(&raw)
            .ok_or_else(|| "no JPEG image data in file".to_string())?;
        let img = image::load_from_memory(jpeg).map_err(|e| e.to_string())?;
        self.write_rgba(img, orientation, max_edge, &out_path, &meta_path, src_len)
    }

    fn read_cached(&self, out_path: &Path, meta_path: &Path, expected_src_len: u64) -> Option<DecodedImage> {
        let meta = fs::read_to_string(meta_path).ok()?;
        let mut parts = meta.trim().split_whitespace();
        let w: u32 = parts.next()?.parse().ok()?;
        let h: u32 = parts.next()?.parse().ok()?;
        let slen: u64 = parts.next()?.parse().ok()?;
        if slen != expected_src_len || w == 0 || h == 0 {
            return None;
        }
        let rgba_len = fs::metadata(out_path).ok()?.len();
        if rgba_len < (w as u64) * (h as u64) * 4 {
            return None;
        }
        Some(DecodedImage {
            width: w,
            height: h,
            rgba_path: out_path.to_path_buf(),
            aspect_ratio: w as f32 / h as f32,
        })
    }

    fn write_rgba(
        &self,
        mut img: DynamicImage,
        orientation: u16,
        max_edge: u32,
        out_path: &Path,
        meta_path: &Path,
        src_len: u64,
    ) -> Result<DecodedImage, String> {
        img = apply_orientation(img, orientation);
        let (w, h) = img.dimensions();
        if max_edge > 0 && (w > max_edge || h > max_edge) {
            img = img.resize(max_edge, max_edge, FilterType::Triangle);
        }
        let rgba = img.to_rgba8();
        let (rw, rh) = rgba.dimensions();
        let mut f = fs::File::create(out_path).map_err(|e| e.to_string())?;
        f.write_all(rgba.as_raw()).map_err(|e| e.to_string())?;
        let _ = fs::write(meta_path, format!("{rw} {rh} {src_len}\n"));
        Ok(DecodedImage {
            width: rw,
            height: rh,
            rgba_path: out_path.to_path_buf(),
            aspect_ratio: if rh > 0 { rw as f32 / rh as f32 } else { 1.5 },
        })
    }
}

fn apply_orientation(img: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}
