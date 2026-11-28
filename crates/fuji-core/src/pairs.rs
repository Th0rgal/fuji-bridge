use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::session::CardPhoto;

/// File kind for camera & local photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameKind {
    Jpeg,
    Raf,
    Heif,
    Other,
}

impl FrameKind {
    pub fn from_filename(name: &str) -> Self {
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "jpg" | "jpeg" => Self::Jpeg,
            "raf" => Self::Raf,
            "hif" | "heif" | "heic" => Self::Heif,
            _ => Self::Other,
        }
    }

    pub fn is_raw(self) -> bool {
        matches!(self, Self::Raf)
    }

    pub fn is_developed(self) -> bool {
        matches!(self, Self::Jpeg | Self::Heif)
    }
}

/// Which formats to copy from the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportFormat {
    #[default]
    JpgOnly,
    JpgAndRaw,
    RawOnly,
}

impl ImportFormat {
    pub fn accepts(self, name: &str) -> bool {
        let kind = FrameKind::from_filename(name);
        match self {
            Self::JpgOnly => kind.is_developed() || kind == FrameKind::Other,
            Self::JpgAndRaw => true,
            Self::RawOnly => kind.is_raw(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::JpgOnly => "JPG",
            Self::JpgAndRaw => "JPG + RAW",
            Self::RawOnly => "RAW",
        }
    }
}

/// A logical shot grouping an optional JPEG/HEIF and its paired `.RAF` raw file by stem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoPair {
    /// Common uppercase stem (e.g. `"DSCF4418"`).
    pub stem: String,
    pub jpeg_handle: Option<u32>,
    pub jpeg_name: Option<String>,
    pub jpeg_bytes: usize,
    pub raw_handle: Option<u32>,
    pub raw_name: Option<String>,
    pub raw_bytes: usize,
    pub captured: Option<String>,
    pub orientation: u16,
    pub jpeg_path: Option<PathBuf>,
    pub raw_path: Option<PathBuf>,
}

impl PhotoPair {
    pub fn has_jpeg(&self) -> bool {
        self.jpeg_name.is_some()
    }

    pub fn has_raw(&self) -> bool {
        self.raw_name.is_some()
    }

    pub fn is_pair(&self) -> bool {
        self.has_jpeg() && self.has_raw()
    }

    pub fn badge(&self) -> Option<&'static str> {
        match (self.has_jpeg(), self.has_raw()) {
            (true, true) => Some("J+R"),
            (false, true) => Some("RAW"),
            _ => None,
        }
    }

    pub fn primary_name(&self) -> &str {
        self.jpeg_name
            .as_deref()
            .or(self.raw_name.as_deref())
            .unwrap_or(&self.stem)
    }

    pub fn handles(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(2);
        if let Some(h) = self.jpeg_handle {
            out.push(h);
        }
        if let Some(h) = self.raw_handle {
            out.push(h);
        }
        out
    }

    pub fn handles_for_format(&self, format: ImportFormat) -> Vec<u32> {
        let mut out = Vec::with_capacity(2);
        if matches!(format, ImportFormat::JpgOnly | ImportFormat::JpgAndRaw)
            && let Some(h) = self.jpeg_handle
        {
            out.push(h);
        }
        if matches!(format, ImportFormat::JpgAndRaw | ImportFormat::RawOnly)
            && let Some(h) = self.raw_handle
        {
            out.push(h);
        }
        out
    }

    pub fn total_bytes(&self) -> usize {
        self.jpeg_bytes + self.raw_bytes
    }
}

pub fn file_stem_upper(name: &str) -> String {
    Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_ascii_uppercase()
}

/// Group camera preview photos into logical pairs (newest first by max handle).
pub fn group_card_photos(photos: &[CardPhoto]) -> Vec<PhotoPair> {
    let mut map: BTreeMap<String, PhotoPair> = BTreeMap::new();
    for photo in photos {
        let stem = file_stem_upper(&photo.name);
        let entry = map.entry(stem.clone()).or_insert_with(|| PhotoPair {
            stem,
            jpeg_handle: None,
            jpeg_name: None,
            jpeg_bytes: 0,
            raw_handle: None,
            raw_name: None,
            raw_bytes: 0,
            captured: photo.captured.clone(),
            orientation: photo.orientation,
            jpeg_path: None,
            raw_path: None,
        });
        match FrameKind::from_filename(&photo.name) {
            FrameKind::Raf => {
                entry.raw_handle = Some(photo.handle);
                entry.raw_name = Some(photo.name.clone());
                entry.raw_bytes = photo.bytes;
                if entry.captured.is_none() {
                    entry.captured = photo.captured.clone();
                }
            }
            _ => {
                entry.jpeg_handle = Some(photo.handle);
                entry.jpeg_name = Some(photo.name.clone());
                entry.jpeg_bytes = photo.bytes;
                entry.orientation = photo.orientation;
                if photo.captured.is_some() {
                    entry.captured = photo.captured.clone();
                }
            }
        }
    }
    let mut pairs: Vec<PhotoPair> = map.into_values().collect();
    pairs.sort_by(|a, b| {
        let ha = a.jpeg_handle.max(a.raw_handle).unwrap_or(0);
        let hb = b.jpeg_handle.max(b.raw_handle).unwrap_or(0);
        hb.cmp(&ha).then_with(|| b.stem.cmp(&a.stem))
    });
    pairs
}

/// Group local files on disk into logical pairs (newest first by stem descending).
pub fn group_local_files(paths: &[PathBuf]) -> Vec<PhotoPair> {
    let mut map: BTreeMap<String, PhotoPair> = BTreeMap::new();
    for path in paths {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let kind = FrameKind::from_filename(name);
        if kind == FrameKind::Other {
            continue;
        }
        let size = std::fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
        let stem = file_stem_upper(name);
        let entry = map.entry(stem.clone()).or_insert_with(|| PhotoPair {
            stem,
            jpeg_handle: None,
            jpeg_name: None,
            jpeg_bytes: 0,
            raw_handle: None,
            raw_name: None,
            raw_bytes: 0,
            captured: None,
            orientation: 1,
            jpeg_path: None,
            raw_path: None,
        });
        if kind.is_raw() {
            entry.raw_name = Some(name.to_string());
            entry.raw_bytes = size;
            entry.raw_path = Some(path.clone());
        } else {
            entry.jpeg_name = Some(name.to_string());
            entry.jpeg_bytes = size;
            entry.jpeg_path = Some(path.clone());
        }
    }
    let mut pairs: Vec<PhotoPair> = map.into_values().collect();
    pairs.sort_by(|a, b| b.stem.cmp(&a.stem));
    pairs
}
