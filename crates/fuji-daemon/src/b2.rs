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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OffloadSummary {
    pub remote: String,
    pub dry_run: bool,
    pub checked: usize,
    pub verified_and_freed: usize,
    pub skipped_unverified: usize,
    pub freed_bytes: u64,
    pub freed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FetchRafSummary {
    pub remote: String,
    pub filename: String,
    pub dest_path: String,
    pub bytes: u64,
    pub sha256_verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolioSyncSummary {
    pub invoked: bool,
    pub ok: bool,
    pub message: String,
    pub reconciled_to_folio: usize,
    pub reconciled_from_folio: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonSettings {
    pub auto_sync: bool,
    pub import_format: String,
}

impl Default for DaemonSettings {
    fn default() -> Self {
        Self {
            auto_sync: true,
            import_format: "jpg-raw".to_string(),
        }
    }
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
               offloaded_local INTEGER NOT NULL DEFAULT 0,
               recipe_film TEXT,
               recipe_signature TEXT,
               recipe_json TEXT
             );",
        )?;
        // Backwards-compatible migration for existing index.db files.
        let _ = conn.execute(
            "ALTER TABLE photos ADD COLUMN offloaded_local INTEGER NOT NULL DEFAULT 0",
            [],
        );
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL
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
            let _ = self.conn.execute(
                "UPDATE photos SET offloaded_local = 0 WHERE name = ?1 AND offloaded_local != 0",
                params![name],
            );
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
            "INSERT INTO photos (name, size, mtime_secs, sha256, archived_b2, offloaded_local, recipe_film, recipe_signature, recipe_json)
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?6, ?7)
             ON CONFLICT(name) DO UPDATE SET
               size = excluded.size,
               mtime_secs = excluded.mtime_secs,
               sha256 = excluded.sha256,
               archived_b2 = CASE WHEN photos.sha256 = excluded.sha256 THEN photos.archived_b2 ELSE 0 END,
               offloaded_local = 0,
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

    pub fn get_settings(&self) -> DaemonSettings {
        let mut s = DaemonSettings::default();
        if let Ok(v) = self.conn.query_row(
            "SELECT value FROM settings WHERE key = 'auto_sync'",
            [],
            |r| r.get::<_, String>(0),
        ) {
            s.auto_sync = v != "0" && v != "false";
        }
        if let Ok(v) = self.conn.query_row(
            "SELECT value FROM settings WHERE key = 'import_format'",
            [],
            |r| r.get::<_, String>(0),
        ) && matches!(v.as_str(), "jpg" | "jpg-raw" | "raw")
        {
            s.import_format = v;
        }
        s
    }

    pub fn set_settings(
        &self,
        auto_sync: Option<bool>,
        import_format: Option<&str>,
    ) -> Result<DaemonSettings, ArchiveError> {
        if let Some(v) = auto_sync {
            self.conn.execute(
                "INSERT INTO settings (key, value) VALUES ('auto_sync', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![if v { "1" } else { "0" }],
            )?;
        }
        if let Some(fmt) = import_format
            && matches!(fmt, "jpg" | "jpg-raw" | "raw")
        {
            self.conn.execute(
                "INSERT INTO settings (key, value) VALUES ('import_format', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![fmt],
            )?;
        }
        Ok(self.get_settings())
    }

    pub fn mark_archived_by_stem(&self, stem: &str, remote: &str) -> Result<usize, ArchiveError> {
        let prefix = format!("{}.%", stem.to_ascii_uppercase());
        let n = self.conn.execute(
            "UPDATE photos SET archived_b2 = 1, archived_remote = COALESCE(archived_remote, ?2)
             WHERE UPPER(name) LIKE ?1 AND archived_b2 = 0",
            params![prefix, remote],
        )?;
        Ok(n)
    }

    pub fn mark_archived(&self, name: &str, remote: &str) -> Result<(), ArchiveError> {
        self.conn.execute(
            "UPDATE photos SET archived_b2 = 1, archived_remote = ?2 WHERE name = ?1",
            params![name, remote],
        )?;
        Ok(())
    }

    pub fn mark_offloaded(&self, name: &str, remote: &str) -> Result<(), ArchiveError> {
        self.conn.execute(
            "UPDATE photos SET archived_b2 = 1, archived_remote = ?2, offloaded_local = 1 WHERE name = ?1",
            params![name, remote],
        )?;
        Ok(())
    }

    pub fn clear_offloaded(&self, name: &str) -> Result<(), ArchiveError> {
        self.conn.execute(
            "UPDATE photos SET offloaded_local = 0 WHERE name = ?1",
            params![name],
        )?;
        Ok(())
    }

    pub fn get_by_name(&self, name: &str) -> Result<Option<(IndexedPhoto, bool, Option<String>)>, ArchiveError> {
        let row = self
            .conn
            .query_row(
                "SELECT name, size, sha256, archived_b2, offloaded_local, archived_remote, recipe_film, recipe_signature
                 FROM photos WHERE name = ?1",
                params![name],
                |r| {
                    let n: String = r.get(0)?;
                    let sz = r.get::<_, i64>(1)? as u64;
                    let sha: String = r.get(2)?;
                    let arch = r.get::<_, i64>(3)? != 0;
                    let off = r.get::<_, i64>(4)? != 0;
                    let rem: Option<String> = r.get(5)?;
                    let film: Option<String> = r.get(6)?;
                    let sig: Option<String> = r.get(7)?;
                    Ok((
                        IndexedPhoto {
                            name: n.clone(),
                            path: PathBuf::from(n),
                            size: sz,
                            sha256: sha,
                            archived_b2: arch,
                            recipe_film: film,
                            recipe_signature: sig,
                        },
                        off,
                        rem,
                    ))
                },
            )
            .ok();
        Ok(row)
    }

    /// Return all `.RAF` entries that have been safely verified in B2 and freed locally.
    pub fn list_offloaded_rafs(&self) -> Result<Vec<IndexedPhoto>, ArchiveError> {
        let mut stmt = self.conn.prepare(
            "SELECT name, size, sha256, archived_b2, recipe_film, recipe_signature
             FROM photos
             WHERE offloaded_local = 1 AND archived_b2 = 1
             ORDER BY name DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let name: String = r.get(0)?;
            Ok(IndexedPhoto {
                name: name.clone(),
                path: PathBuf::from(name),
                size: r.get::<_, i64>(1)? as u64,
                sha256: r.get(2)?,
                archived_b2: r.get::<_, i64>(3)? != 0,
                recipe_film: r.get(4)?,
                recipe_signature: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            let item = row?;
            if FrameKind::from_filename(&item.name) == FrameKind::Raf {
                out.push(item);
            }
        }
        Ok(out)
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
        Self::archive_with_progress(photos_dir, cache_dir, remote, dry_run, |_, _, _| {})
    }

    pub fn archive_with_progress<F>(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: Option<&str>,
        dry_run: bool,
        mut on_progress: F,
    ) -> Result<ArchiveSummary, ArchiveError>
    where
        F: FnMut(usize, usize, f64),
    {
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

        let total_to_upload = to_upload.len();
        let started = std::time::Instant::now();
        let mut uploaded = 0usize;
        let mut uploaded_bytes = 0u64;
        let mut uploaded_names = Vec::new();

        on_progress(0, total_to_upload, 0.0);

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
            let elapsed = started.elapsed().as_secs_f64().max(0.05);
            on_progress(uploaded, total_to_upload, uploaded_bytes as f64 / elapsed);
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

    /// Verify that `filename` exists in `remote` with a matching SHA-256 checksum (via `rclone hashsum sha256`,
    /// falling back to `_manifests/*-SHA256SUMS.txt` + remote size match when the backend omits sha256).
    pub fn verify_remote_sha256(
        remote: &str,
        filename: &str,
        expected_sha256: &str,
        expected_size: u64,
    ) -> Result<bool, ArchiveError> {
        let remote = remote.trim_end_matches('/');
        let target = format!("{remote}/{filename}");
        // 1. Direct rclone sha256 hashsum check (supported by Backblaze B2 when uploaded with sha256 or rclone)
        if let Ok(out) = Command::new("rclone")
            .args(["hashsum", "sha256", "--no-traverse", &target])
            .output()
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if let Some(hash) = line.split_whitespace().next()
                    && hash.len() == 64
                {
                    return Ok(hash.eq_ignore_ascii_case(expected_sha256));
                }
            }
        }
        // 2. Fallback: verify exact remote size via lsjson AND confirm SHA-256 appears in a dated B2 manifest
        let sizes = Self::list_remote_sizes(remote)?;
        if sizes.get(filename).copied() != Some(expected_size) {
            return Ok(false);
        }
        let manifests_remote = format!("{remote}/_manifests");
        let list_out = Command::new("rclone")
            .args(["lsf", "--files-only", &manifests_remote])
            .output()
            .map_err(|e| ArchiveError::Rclone(e.to_string()))?;
        if !list_out.status.success() {
            return Ok(false);
        }
        let mut manifests: Vec<String> = String::from_utf8_lossy(&list_out.stdout)
            .lines()
            .map(str::trim)
            .filter(|s| s.ends_with("-SHA256SUMS.txt"))
            .map(ToOwned::to_owned)
            .collect();
        manifests.sort();
        manifests.reverse();
        let needle = format!("{}  {}", expected_sha256.to_ascii_lowercase(), filename);
        for mf in manifests.into_iter().take(5) {
            if let Ok(cat) = Command::new("rclone")
                .args(["cat", &format!("{manifests_remote}/{mf}")])
                .output()
                && cat.status.success()
                && String::from_utf8_lossy(&cat.stdout)
                    .lines()
                    .any(|l| l.trim().eq_ignore_ascii_case(&needle))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Safely free local `.RAF` files that are verified in Backblaze B2 with a matching SHA-256.
    /// Never removes `.JPG` files or any `.RAF` whose B2 checksum verification fails.
    pub fn offload_verified_rafs(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: Option<&str>,
        dry_run: bool,
        only_stems: Option<&[String]>,
    ) -> Result<OffloadSummary, ArchiveError> {
        let remote_str = remote
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(ArchiveError::NotConfigured)?
            .trim_end_matches('/')
            .to_string();
        Self::offload_verified_rafs_with(
            photos_dir,
            cache_dir,
            &remote_str,
            dry_run,
            only_stems,
            |fname, sha, sz| Self::verify_remote_sha256(&remote_str, fname, sha, sz),
        )
    }

    /// Testable core for `offload_verified_rafs` taking an injected remote SHA-256 verifier.
    pub fn offload_verified_rafs_with<F>(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: &str,
        dry_run: bool,
        only_stems: Option<&[String]>,
        mut verifier: F,
    ) -> Result<OffloadSummary, ArchiveError>
    where
        F: FnMut(&str, &str, u64) -> Result<bool, ArchiveError>,
    {
        let remote = remote.trim_end_matches('/');
        let index = PhotoIndex::open(cache_dir)?;
        let indexed = index.scan_directory(photos_dir)?;

        // Collect uppercase stems that have a local JPEG so we keep local JPEG + thumbnails intact.
        let mut jpeg_stems = std::collections::HashSet::new();
        for p in &indexed {
            if FrameKind::from_filename(&p.name) == FrameKind::Jpeg
                && let Some(stem) = Path::new(&p.name).file_stem().and_then(|s| s.to_str())
            {
                jpeg_stems.insert(stem.to_ascii_uppercase());
            }
        }

        let filter_set: Option<std::collections::HashSet<String>> = only_stems.map(|stems| {
            stems
                .iter()
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .collect()
        });

        let mut checked = 0usize;
        let mut verified_and_freed = 0usize;
        let mut skipped_unverified = 0usize;
        let mut freed_bytes = 0u64;
        let mut freed_files = Vec::new();

        for photo in &indexed {
            if FrameKind::from_filename(&photo.name) != FrameKind::Raf {
                continue;
            }
            let stem_upper = Path::new(&photo.name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            if let Some(ref wanted) = filter_set
                && !wanted.contains(&stem_upper)
            {
                continue;
            }
            checked += 1;
            // Safety rule 1: must be marked archived in B2 AND have a local JPEG sibling intact.
            if !photo.archived_b2 || !jpeg_stems.contains(&stem_upper) {
                skipped_unverified += 1;
                continue;
            }
            // Safety rule 2: re-hash local file & verify matching SHA-256 on B2 before touching disk.
            let local_sha = sha256_file(&photo.path)?;
            if !local_sha.eq_ignore_ascii_case(&photo.sha256) {
                skipped_unverified += 1;
                continue;
            }
            let verified = verifier(&photo.name, &local_sha, photo.size).unwrap_or(false);
            if !verified {
                skipped_unverified += 1;
                continue;
            }
            if !dry_run {
                fs::remove_file(&photo.path)?;
                index.mark_offloaded(&photo.name, remote)?;
            }
            verified_and_freed += 1;
            freed_bytes += photo.size;
            freed_files.push(photo.name.clone());
        }

        Ok(OffloadSummary {
            remote: remote.to_string(),
            dry_run,
            checked,
            verified_and_freed,
            skipped_unverified,
            freed_bytes,
            freed_files,
        })
    }

    /// Re-fetch an offloaded `.RAF` file from Backblaze B2 back into `photos_dir`, verifying SHA-256.
    pub fn fetch_offloaded_raf(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: Option<&str>,
        filename: &str,
    ) -> Result<FetchRafSummary, ArchiveError> {
        let index = PhotoIndex::open(cache_dir)?;
        let saved_remote = index
            .get_by_name(filename)?
            .and_then(|(_, _, rem)| rem);
        let remote_str = remote
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(saved_remote)
            .ok_or(ArchiveError::NotConfigured)?;
        let remote_clean = remote_str.trim_end_matches('/').to_string();
        Self::fetch_offloaded_raf_with(
            photos_dir,
            cache_dir,
            &remote_clean,
            filename,
            |fname, part_path| {
                let src = format!("{remote_clean}/{fname}");
                let out = Command::new("rclone")
                    .args(["copyto", "--no-traverse", &src])
                    .arg(part_path)
                    .output()
                    .map_err(|e| ArchiveError::Rclone(e.to_string()))?;
                if !out.status.success() {
                    return Err(ArchiveError::Rclone(
                        String::from_utf8_lossy(&out.stderr).trim().to_string(),
                    ));
                }
                Ok(())
            },
        )
    }

    /// Testable core for `fetch_offloaded_raf` taking an injected downloader closure.
    pub fn fetch_offloaded_raf_with<F>(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: &str,
        filename: &str,
        mut downloader: F,
    ) -> Result<FetchRafSummary, ArchiveError>
    where
        F: FnMut(&str, &Path) -> Result<(), ArchiveError>,
    {
        let clean_name = Path::new(filename)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| ArchiveError::Rclone("invalid RAF filename".into()))?;
        fs::create_dir_all(photos_dir)?;
        let index = PhotoIndex::open(cache_dir)?;
        let expected_sha = index.get_by_name(clean_name)?.map(|(p, _, _)| p.sha256);

        let dest = photos_dir.join(clean_name);
        let part = photos_dir.join(format!(".{clean_name}.b2part"));
        let _ = fs::remove_file(&part);
        downloader(clean_name, &part)?;

        let actual_sha = sha256_file(&part)?;
        let sha_verified = match expected_sha {
            Some(ref exp) => {
                if !actual_sha.eq_ignore_ascii_case(exp) {
                    let _ = fs::remove_file(&part);
                    return Err(ArchiveError::Rclone(format!(
                        "SHA-256 mismatch on downloaded {clean_name} (expected {exp}, got {actual_sha})"
                    )));
                }
                true
            }
            None => false,
        };
        let bytes = fs::metadata(&part)?.len();
        fs::rename(&part, &dest)?;
        let _ = index.index_file(&dest)?;
        index.mark_archived(clean_name, remote.trim_end_matches('/'))?;
        index.clear_offloaded(clean_name)?;

        Ok(FetchRafSummary {
            remote: remote.trim_end_matches('/').to_string(),
            filename: clean_name.to_string(),
            dest_path: dest.display().to_string(),
            bytes,
            sha256_verified: sha_verified,
        })
    }
}

/// Best-effort handoff to local `folio-photosd` via `folio-photos-cli` so imported Fuji shots
/// appear in Folio Photos Desktop & Android within seconds.
pub struct FolioHandoff;

impl FolioHandoff {
    pub fn sync_dir(photos_dir: &Path) -> FolioSyncSummary {
        let dir_str = photos_dir.display().to_string();
        let params = serde_json::json!({ "path": dir_str, "source": "fuji" }).to_string();
        match Command::new("folio-photos-cli")
            .args(["import_dir", &params])
            .output()
        {
            Ok(out) if out.status.success() => {
                let _ = Command::new("folio-photos-cli")
                    .args(["sync_now", "{}"])
                    .output();
                FolioSyncSummary {
                    invoked: true,
                    ok: true,
                    message: format!("Synced {} to Folio Photos", dir_str),
                    reconciled_to_folio: 0,
                    reconciled_from_folio: 0,
                }
            }
            Ok(out) => FolioSyncSummary {
                invoked: true,
                ok: false,
                message: String::from_utf8_lossy(&out.stderr).trim().to_string(),
                reconciled_to_folio: 0,
                reconciled_from_folio: 0,
            },
            Err(e) => FolioSyncSummary {
                invoked: false,
                ok: false,
                message: format!("folio-photos-cli unavailable: {e}"),
                reconciled_to_folio: 0,
                reconciled_from_folio: 0,
            },
        }
    }

    /// Bidirectional B2 status reconciliation between `fuji-bridged` and `folio-photosd`:
    /// pushes archived Fuji items to Folio (`reconcile_b2`) and marks any stems Folio already
    /// archived in B2 back into `fuji-bridged`'s SQLite index.
    pub fn reconcile_b2(
        photos_dir: &Path,
        cache_dir: &Path,
        remote: Option<&str>,
    ) -> FolioSyncSummary {
        let mut base = Self::sync_dir(photos_dir);
        if !base.ok {
            return base;
        }
        let Ok(index) = PhotoIndex::open(cache_dir) else {
            return base;
        };
        let indexed = index.scan_directory(photos_dir).unwrap_or_default();
        let remote_str = remote.unwrap_or("b2:th0rgal-archives/pictures/fuji");
        let b2_prefix = remote_str
            .split_once(':')
            .map(|(_, rest)| {
                rest.split_once('/')
                    .map(|(_, p)| p.trim_end_matches('/'))
                    .unwrap_or("pictures/fuji")
            })
            .unwrap_or("pictures/fuji");
        let items: Vec<serde_json::Value> = indexed
            .iter()
            .filter(|p| p.archived_b2)
            .map(|p| {
                let stem = Path::new(&p.name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("");
                serde_json::json!({
                    "sha256": p.sha256,
                    "stem": stem,
                    "b2_key": format!("{b2_prefix}/{}", p.name),
                })
            })
            .collect();
        let params = serde_json::json!({ "items": items }).to_string();
        if let Ok(out) = Command::new("folio-photos-cli")
            .args(["reconcile_b2", &params])
            .output()
            && out.status.success()
            && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
        {
            base.reconciled_to_folio = val
                .get("updated")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            if let Some(stems) = val.get("archived_stems").and_then(|v| v.as_array()) {
                let mut from_folio = 0usize;
                for st in stems.iter().filter_map(|v| v.as_str()) {
                    if let Ok(n) = index.mark_archived_by_stem(st, remote_str) {
                        from_folio += n;
                    }
                }
                base.reconciled_from_folio = from_folio;
            }
        }
        base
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
