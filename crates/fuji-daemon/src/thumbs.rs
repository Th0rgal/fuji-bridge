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
/// (in `$XDG_CACHE_HOME/fuji-bridge/rgba`) so `FujiDesktop` (`lean-ui`) can `mmap` them directly into
/// Vulkan textures without blocking its UI thread.
pub struct ThumbStore {
    rgba_dir: PathBuf,
}

impl ThumbStore {
    pub fn new(cache_dir: &Path) -> Self {
        let rgba_dir = cache_dir.join("rgba");
        let _ = fs::create_dir_all(&rgba_dir);
        Self { rgba_dir }
    }

    pub fn decode_to_rgba(
        &self,
        source: &Path,
        max_edge: u32,
    ) -> Result<DecodedImage, String> {
        let raw = fs::read(source).map_err(|e| e.to_string())?;
        let orientation = Exif::orientation(&raw).unwrap_or(1);
        let jpeg = Exif::jpeg_slice(&raw)
            .ok_or_else(|| "no JPEG image data in file".to_string())?;
        let mut img = image::load_from_memory(jpeg).map_err(|e| e.to_string())?;
        img = apply_orientation(img, orientation);
        let (w, h) = img.dimensions();
        if max_edge > 0 && (w > max_edge || h > max_edge) {
            img = img.resize(max_edge, max_edge, FilterType::Triangle);
        }
        let rgba = img.to_rgba8();
        let (rw, rh) = rgba.dimensions();
        let key = source
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("photo");
        let out_path = self.rgba_dir.join(format!("{key}.{max_edge}.rgba"));
        let mut f = fs::File::create(&out_path).map_err(|e| e.to_string())?;
        f.write_all(rgba.as_raw()).map_err(|e| e.to_string())?;
        Ok(DecodedImage {
            width: rw,
            height: rh,
            rgba_path: out_path,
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
