use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::bytes::Fuji;

/// A photo being copied, streamed to a hidden `.<name>.<total>.part` file next to its final path.
///
/// Every window goes to disk as it arrives, so memory stays flat and an interrupted run resumes
/// from the last 512-byte boundary on disk.
pub struct PartFile {
    pub path: PathBuf,
    pub destination: PathBuf,
    file: Option<File>,
    length: usize,
    pub resumed: usize,
}

impl PartFile {
    pub fn open(directory: &Path, name: &str, total: usize) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let destination = directory.join(name);
        let path = directory.join(Self::part_name(name, total));

        // Remove stale `.part` files for this photo at a different expected size.
        for stale in Self::parts(name, directory) {
            if stale != path {
                let _ = fs::remove_file(stale);
            }
        }

        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)?;
        let size = file.seek(SeekFrom::End(0))? as usize;
        let keep = if size <= total { (size / 512) * 512 } else { 0 };
        file.set_len(keep as u64)?;
        file.seek(SeekFrom::Start(keep as u64))?;

        Ok(Self {
            path,
            destination,
            file: Some(file),
            length: keep,
            resumed: keep,
        })
    }

    pub fn length(&self) -> usize {
        self.length
    }

    pub fn append(&mut self, data: &[u8]) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        if let Some(f) = self.file.as_mut() {
            f.write_all(data)?;
            self.length += data.len();
        }
        Ok(())
    }

    pub fn truncate(&mut self, offset: usize) -> io::Result<()> {
        if let Some(f) = self.file.as_mut() {
            f.set_len(offset as u64)?;
            f.seek(SeekFrom::Start(offset as u64))?;
            self.length = offset;
        }
        Ok(())
    }

    /// Syncs and atomically moves the completed file into place.
    pub fn finish(mut self) -> io::Result<()> {
        if let Some(f) = self.file.take() {
            f.sync_all()?;
            drop(f);
        }
        fs::rename(&self.path, &self.destination)?;
        Ok(())
    }

    /// Flushes partial bytes to disk and keeps the `.part` file for the next run.
    pub fn close(mut self) {
        if let Some(f) = self.file.take() {
            let _ = f.sync_all();
            drop(f);
        }
    }

    pub fn part_name(name: &str, total: usize) -> String {
        format!(".{name}.{total}.part")
    }

    pub fn parts(name: &str, directory: &Path) -> Vec<PathBuf> {
        let prefix = format!(".{name}.");
        let Ok(entries) = fs::read_dir(directory) else {
            return Vec::new();
        };
        entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with(&prefix) && n.ends_with(".part"))
                    .unwrap_or(false)
            })
            .collect()
    }

    /// Total bytes currently held in hidden `.part` files inside `directory`.
    pub fn pending(directory: &Path) -> usize {
        let Ok(entries) = fs::read_dir(directory) else {
            return 0;
        };
        entries
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .map(|n| n.starts_with('.') && n.ends_with(".part"))
                    .unwrap_or(false)
            })
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len() as usize)
            .sum()
    }
}

/// Integrity checks for saved camera files (JPEG SOI/EOI and Fujifilm RAF magic/size).
pub struct FileCheck;

impl FileCheck {
    pub fn is_jpeg(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg"))
            .unwrap_or(false)
    }

    pub fn is_raf(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("raf"))
            .unwrap_or(false)
    }

    /// Checks whether a JPEG file begins with `FF D8` and contains `FF D9` in its last 64 bytes.
    pub fn jpeg_complete(path: &Path) -> bool {
        if !Self::is_jpeg(path) {
            return true;
        }
        let Ok(mut f) = File::open(path) else {
            return false;
        };
        let mut head = [0u8; 2];
        if f.read_exact(&mut head).is_err() || head != [0xff, 0xd8] {
            return false;
        }
        let Ok(size) = f.seek(SeekFrom::End(0)) else {
            return false;
        };
        if size <= 4 {
            return false;
        }
        let tail_len = size.min(64);
        if f.seek(SeekFrom::Start(size - tail_len)).is_err() {
            return false;
        }
        let mut end = Vec::with_capacity(tail_len as usize);
        if f.read_to_end(&mut end).is_err() {
            return false;
        }
        end.windows(2).any(|w| w == [0xff, 0xd9])
    }

    /// Checks whether a RAF file begins with the 16-byte `FUJIFILMCCD-RAW ` magic (or passes when small synthetic test files are allowed).
    pub fn raf_complete(path: &Path, expected_size: Option<usize>) -> bool {
        if !Self::is_raf(path) {
            return true;
        }
        let Ok(mut f) = File::open(path) else {
            return false;
        };
        let Ok(size) = f.seek(SeekFrom::End(0)) else {
            return false;
        };
        if let Some(exp) = expected_size
            && size as usize != exp
        {
            return false;
        }
        if size < 16 {
            return false;
        }
        if f.seek(SeekFrom::Start(0)).is_err() {
            return false;
        }
        let mut magic = [0u8; 16];
        f.read_exact(&mut magic).is_ok() && &magic == Fuji::RAF_MAGIC
    }

    /// Unified completeness check for saved camera files.
    pub fn complete(path: &Path, expected_size: Option<usize>) -> bool {
        if Self::is_jpeg(path) {
            Self::jpeg_complete(path)
        } else if Self::is_raf(path) {
            Self::raf_complete(path, expected_size)
        } else {
            path.exists()
        }
    }
}
