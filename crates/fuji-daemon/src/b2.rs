use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use fuji_core::{FrameKind, Recipe, RecipeReader};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error("Backblaze B2 remote is not configured (set FUJI_BRIDGE_B2_REMOTE or programs.fuji-bridge.b2.remote)")]
    NotConfigured,
    #[error("rclone failed: {0}")]
    Rclone(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedPhoto {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    pub archived_b2: bool,
    pub recipe_film: Option<String>,
    pub recipe_signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveSummary {
    pub remote: String,
    pub dry_run: bool,
    pub scanned: usize,
    pub already_archived: usize,
    pub uploaded: usize,
    pub uploaded_bytes: u64,
    pub manifest_name: Option<String>,
    pub files: Vec<String>,
}

/// Local SQLite index for SHA-256 digests, parsed Fujifilm recipes, and Backblaze B2 archive status.
pub struct PhotoIndex {
    conn: Connection,
}

impl PhotoIndex {
    pub fn open(cache_dir: &Path) -> Result<Self, ArchiveError> {
        fs::create_dir_all(cache_dir)?;
        let db_path = cache_dir.join("index.db");
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS photos (
               name TEXT PRIMARY KEY,
               size INTEGER NOT NULL,
               mtime_secs INTEGER NOT NULL,
               sha256 TEXT NOT NULL,
               archived_b2 INTEGER NOT NULL DEFAULT 0,
               archived_remote TEXT,
               recipe_film TEXT,
               recipe_signature TEXT,
               recipe_json TEXT
             );",
        )?;
        Ok(Self { conn })
    }

    /// Ensure `path` is indexed (recomputing SHA-256 & MakerNote only when size/mtime changed).
    pub fn index_file(&self, path: &Path) -> Result<IndexedPhoto, ArchiveError> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let meta = fs::metadata(path)?;
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let existing: Option<(u64, i64, String, bool, Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT size, mtime_secs, sha256, archived_b2, recipe_film, recipe_signature
                 FROM photos WHERE name = ?1",
                params![name],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)? as u64,
                        row.get(1)?,
                        row.get(2)?,
                        row.get::<_, i64>(3)? != 0,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .ok();

        if let Some((sz, mt, sha256, archived_b2, recipe_film, recipe_signature)) = existing
            && sz == size
            && mt == mtime
        {
            return Ok(IndexedPhoto {
                name,
                path: path.to_path_buf(),
                size,
                sha256,
                archived_b2,
                recipe_film,
                recipe_signature,
            });
        }

        let sha256 = sha256_file(path)?;
        let (recipe_opt, _) = RecipeReader::read_file(path);
        let recipe_film = recipe_opt.as_ref().map(|r| r.film.clone());
        let recipe_signature = recipe_opt.as_ref().map(Recipe::signature);
        let recipe_json = recipe_opt
            .as_ref()
            .and_then(|r| serde_json::to_string(r).ok());

        self.conn.execute(
            "INSERT INTO photos (name, size, mtime_secs, sha256, archived_b2, recipe_film, recipe_signature, recipe_json)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7)
             ON CONFLICT(name) DO UPDATE SET
               size = excluded.size,
               mtime_secs = excluded.mtime_secs,
               sha256 = excluded.sha256,
               archived_b2 = CASE WHEN photos.sha256 = excluded.sha256 THEN photos.archived_b2 ELSE 0 END,
               recipe_film = excluded.recipe_film,
               recipe_signature = excluded.recipe_signature,
               recipe_json = excluded.recipe_json",
            params![
                name,
                size as i64,
                mtime,
                sha256,
                recipe_film,
                recipe_signature,
                recipe_json
            ],
        )?;

        Ok(IndexedPhoto {
            name,
            path: path.to_path_buf(),
            size,
            sha256,
            archived_b2: false,
            recipe_film,
            recipe_signature,
        })
    }

    pub fn mark_archived(&self, name: &str, remote: &str) -> Result<(), ArchiveError> {
        self.conn.execute(
            "UPDATE photos SET archived_b2 = 1, archived_remote = ?2 WHERE name = ?1",
            params![name, remote],
        )?;
        Ok(())
    }

    pub fn scan_directory(&self, dir: &Path) -> Result<Vec<IndexedPhoto>, ArchiveError> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') || FrameKind::from_filename(name) == FrameKind::Other {
                continue;
            }
            out.push(self.index_file(&path)?);
        }
        out.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(out)
    }

    pub fn recipe_groups(&self, dir: &Path) -> Result<Vec<(Recipe, usize, String)>, ArchiveError> {
        let _ = self.scan_directory(dir)?;
        let mut stmt = self.conn.prepare(
            "SELECT recipe_json, COUNT(*) AS cnt, MAX(name) AS sample
             FROM photos
             WHERE recipe_json IS NOT NULL
             GROUP BY recipe_signature
             ORDER BY cnt DESC, sample DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let json: String = row.get(0)?;
            let count: i64 = row.get(1)?;
            let sample: String = row.get(2)?;
            Ok((json, count as usize, sample))
        })?;
        let mut groups = Vec::new();
        for row in rows {
            let (json, count, sample) = row?;
            if let Ok(recipe) = serde_json::from_str::<Recipe>(&json) {
                groups.push((recipe, count, sample));
            }
        }
        Ok(groups)
    }
}

#[derive(Deserialize)]
struct RcloneEntry {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Size")]
    size: i64,
    #[serde(rename = "IsDir")]
    is_dir: bool,
}

/// Opt-in Backblaze B2 archiver (`b2:th0rgal-archives/pictures/fuji`) using the user's provisioned
/// `rclone` remote without ever persisting plaintext keys inside Fuji Bridge.
pub struct B2Archiver;

impl B2Archiver {
    pub fn archive(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: Option<&str>,
        dry_run: bool,
    ) -> Result<ArchiveSummary, ArchiveError> {
        let remote = remote
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(ArchiveError::NotConfigured)?;
        let remote = remote.trim_end_matches('/');

        let index = PhotoIndex::open(cache_dir)?;
        let indexed = index.scan_directory(photos_dir)?;

        // Query existing files on B2 if rclone is available (or empty map in dry-run if offline).
        let remote_sizes = Self::list_remote_sizes(remote).unwrap_or_default();

        let mut already_archived = 0usize;
        let mut to_upload = Vec::new();
        for photo in &indexed {
            if let Some(&rsize) = remote_sizes.get(&photo.name)
                && rsize == photo.size
            {
                let _ = index.mark_archived(&photo.name, remote);
                already_archived += 1;
            } else if photo.archived_b2 && remote_sizes.is_empty() && dry_run {
                already_archived += 1;
            } else {
                to_upload.push(photo.clone());
            }
        }

        let mut uploaded = 0usize;
        let mut uploaded_bytes = 0u64;
        let mut uploaded_names = Vec::new();

        for photo in &to_upload {
            uploaded_names.push(photo.name.clone());
            if !dry_run {
                let dest = format!("{remote}/{}", photo.name);
                let out = Command::new("rclone")
                    .args(["copyto", "--no-traverse"])
                    .arg(&photo.path)
                    .arg(&dest)
                    .output()
                    .map_err(|e| ArchiveError::Rclone(e.to_string()))?;
                if !out.status.success() {
                    return Err(ArchiveError::Rclone(
                        String::from_utf8_lossy(&out.stderr).trim().to_string(),
                    ));
                }
                index.mark_archived(&photo.name, remote)?;
            }
            uploaded += 1;
            uploaded_bytes += photo.size;
        }

        let manifest_name = if !to_upload.is_empty() {
            let date = Utc::now().format("%Y-%m-%d");
            let name = format!("{date}-SHA256SUMS.txt");
            let mut manifest_lines: Vec<String> = indexed
                .iter()
                .map(|p| format!("{}  {}", p.sha256, p.name))
                .collect();
            manifest_lines.sort();
            let manifest_body = manifest_lines.join("\n") + "\n";

            if !dry_run {
                let tmp = cache_dir.join(&name);
                fs::write(&tmp, &manifest_body)?;
                let dest = format!("{remote}/_manifests/{name}");
                let out = Command::new("rclone")
                    .args(["copyto", "--no-traverse"])
                    .arg(&tmp)
                    .arg(&dest)
                    .output()
                    .map_err(|e| ArchiveError::Rclone(e.to_string()))?;
                let _ = fs::remove_file(&tmp);
                if !out.status.success() {
                    return Err(ArchiveError::Rclone(
                        String::from_utf8_lossy(&out.stderr).trim().to_string(),
                    ));
                }
            }
            Some(format!("_manifests/{name}"))
        } else {
            None
        };

        Ok(ArchiveSummary {
            remote: remote.to_string(),
            dry_run,
            scanned: indexed.len(),
            already_archived,
            uploaded,
            uploaded_bytes,
            manifest_name,
            files: uploaded_names,
        })
    }

    fn list_remote_sizes(remote: &str) -> Result<HashMap<String, u64>, ArchiveError> {
        let out = Command::new("rclone")
            .args(["lsjson", "--files-only", "--max-depth", "1", remote])
            .output()
            .map_err(|e| ArchiveError::Rclone(e.to_string()))?;
        if !out.status.success() {
            return Err(ArchiveError::Rclone(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        let entries: Vec<RcloneEntry> = serde_json::from_slice(&out.stdout)
            .map_err(|e| ArchiveError::Rclone(e.to_string()))?;
        Ok(entries
            .into_iter()
            .filter(|e| !e.is_dir && e.size >= 0)
            .map(|e| (e.name, e.size as u64))
            .collect())
    }
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}
