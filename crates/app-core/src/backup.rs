use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::models::{AppError, BackupSnapshot};

/// Extension for the raw snapshot file (exact copy of the original bytes).
pub const BACKUP_CONTENT_EXT: &str = "bak";
/// Extension for the JSON metadata sidecar describing a snapshot.
pub const BACKUP_META_EXT: &str = "json";
/// Upper bound on unique-name suffix attempts before giving up.
const MAX_BACKUP_NAME_ATTEMPTS: usize = 1000;

/// Result of restoring a snapshot over the current file.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    /// User-facing path that was restored.
    pub path: PathBuf,
    /// Snapshot that was restored.
    pub snapshot: BackupSnapshot,
    /// Safety backup of the file as it existed immediately before restoring
    /// (absent when the target did not exist).
    pub safety_backup: Option<BackupSnapshot>,
    /// Whether the recorded permissions were applied and verified.
    pub permissions_restored: bool,
}

/// Local, namespaced backup storage rooted at `<XDG_DATA_HOME>/sysdeck/backups`.
///
/// Every snapshot consists of two files sharing one unique id:
/// - `<id>.bak` — the exact original bytes,
/// - `<id>.json` — [`BackupSnapshot`] metadata (path, hash, size, permissions, label).
///
/// Creation never overwrites an existing snapshot: files are opened with
/// `create_new`, and a numeric suffix is appended on collision.
#[derive(Debug, Clone)]
pub struct BackupStore {
    dir: PathBuf,
}

impl BackupStore {
    /// Creates a store rooted at `dir`. The directory is created lazily on first write.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Root directory holding snapshot files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn content_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{BACKUP_CONTENT_EXT}"))
    }

    fn meta_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{BACKUP_META_EXT}"))
    }

    /// Backs up `path` and verifies the copy byte-for-byte before reporting success.
    ///
    /// Fails (leaving `path` untouched and no snapshot behind) when the file
    /// cannot be read, the backups directory cannot be written, or the written
    /// copy does not match the original hash.
    pub fn create_backup(
        &self,
        path: &Path,
        label: Option<&str>,
    ) -> Result<BackupSnapshot, AppError> {
        self.create_backup_with_candidate(path, label, None)
    }

    /// Like [`Self::create_backup`], but starts from `candidate_id` (used by tests
    /// and deterministic callers). The id is still made unique on collision.
    fn create_backup_with_candidate(
        &self,
        path: &Path,
        label: Option<&str>,
        candidate_id: Option<&str>,
    ) -> Result<BackupSnapshot, AppError> {
        if path.as_os_str().is_empty() {
            return Err(AppError::InvalidInput("path must not be empty".to_string()));
        }

        let meta = fs::metadata(path).map_err(|err| map_io_err(path, err))?;
        if meta.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "cannot back up directory: {}",
                path.display()
            )));
        }
        if !meta.is_file() {
            return Err(AppError::Unsupported(format!(
                "only regular files can be backed up: {}",
                path.display()
            )));
        }

        // Read once and hash those exact bytes; the copy is verified against this hash.
        let original = fs::read(path).map_err(|err| map_io_err(path, err))?;
        let sha256 = sha256_hex(&original);
        let size_bytes = u64::try_from(original.len()).unwrap_or(u64::MAX);
        let permissions = unix_mode(&meta);
        let created_at = iso8601_utc(unix_now_secs());

        fs::create_dir_all(&self.dir).map_err(|err| map_io_err(&self.dir, err))?;

        let base = candidate_id
            .map(str::to_string)
            .unwrap_or_else(unique_id_base);

        for attempt in 0..MAX_BACKUP_NAME_ATTEMPTS {
            let id = if attempt == 0 {
                base.clone()
            } else {
                format!("{base}-{attempt}")
            };
            validate_backup_id(&id)?;

            let content_path = self.content_path(&id);
            let mut content_file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&content_path)
            {
                Ok(file) => file,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(map_io_err(&content_path, err)),
            };

            // From here on, only files created by this attempt may be removed.
            content_file
                .write_all(&original)
                .map_err(|err| map_io_err(&content_path, err))?;
            if let Err(err) = content_file.sync_all() {
                let _ = fs::remove_file(&content_path);
                return Err(map_io_err(&content_path, err));
            }
            drop(content_file);

            if let Some(mode) = permissions {
                // Best-effort: contents are authoritative, permissions are metadata.
                let _ = fs::set_permissions(&content_path, permissions_from_mode(mode));
            }

            let snapshot = BackupSnapshot {
                id: id.clone(),
                created_at: created_at.clone(),
                original_path: path.to_path_buf(),
                sha256: sha256.clone(),
                label: label.map(str::to_string),
                size_bytes,
                permissions,
            };
            let json = serde_json::to_string_pretty(&snapshot).map_err(|err| {
                let _ = fs::remove_file(&content_path);
                AppError::BackupFailed(format!("failed to serialize backup metadata: {err}"))
            })?;

            let meta_path = self.meta_path(&id);
            let mut meta_file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&meta_path)
            {
                Ok(file) => file,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Metadata name taken; drop our content copy and try the next suffix.
                    let _ = fs::remove_file(&content_path);
                    continue;
                }
                Err(err) => {
                    let _ = fs::remove_file(&content_path);
                    return Err(map_io_err(&meta_path, err));
                }
            };

            let meta_written = meta_file
                .write_all(json.as_bytes())
                .and_then(|()| meta_file.write_all(b"\n"))
                .and_then(|()| meta_file.sync_all());
            if let Err(err) = meta_written {
                drop(meta_file);
                let _ = fs::remove_file(&content_path);
                let _ = fs::remove_file(&meta_path);
                return Err(map_io_err(&meta_path, err));
            }
            drop(meta_file);

            // Verify the snapshot on disk actually matches the original bytes and metadata.
            if let Err(err) = self.verify_snapshot(&id, &sha256, size_bytes) {
                let _ = fs::remove_file(&content_path);
                let _ = fs::remove_file(&meta_path);
                return Err(err);
            }
            return self.read_snapshot(&id);
        }

        Err(AppError::BackupFailed(format!(
            "could not allocate a unique backup name after {MAX_BACKUP_NAME_ATTEMPTS} attempts in {}",
            self.dir.display()
        )))
    }

    fn verify_snapshot(
        &self,
        id: &str,
        expected_sha256: &str,
        expected_size: u64,
    ) -> Result<(), AppError> {
        let content_path = self.content_path(id);
        let bytes = fs::read(&content_path).map_err(|err| map_io_err(&content_path, err))?;
        let actual_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let actual_sha256 = sha256_hex(&bytes);

        if actual_size != expected_size || actual_sha256 != expected_sha256 {
            return Err(AppError::BackupFailed(format!(
                "backup verification failed for {}: expected {expected_size} bytes / {expected_sha256}, got {actual_size} bytes / {actual_sha256}",
                content_path.display()
            )));
        }

        // Metadata must exist and parse back to the same identity/hash.
        let snapshot = self.read_snapshot(id)?;
        if snapshot.id != id
            || snapshot.sha256 != expected_sha256
            || snapshot.size_bytes != expected_size
        {
            return Err(AppError::BackupFailed(format!(
                "backup metadata verification failed for {}",
                self.meta_path(id).display()
            )));
        }

        Ok(())
    }

    fn read_snapshot(&self, id: &str) -> Result<BackupSnapshot, AppError> {
        validate_backup_id(id)?;
        let meta_path = self.meta_path(id);
        let raw = fs::read_to_string(&meta_path).map_err(|err| map_io_err(&meta_path, err))?;
        let snapshot: BackupSnapshot = serde_json::from_str(&raw).map_err(|err| {
            AppError::BackupFailed(format!(
                "backup metadata at {} is corrupt: {err}",
                meta_path.display()
            ))
        })?;
        if snapshot.id != id {
            return Err(AppError::BackupFailed(format!(
                "backup metadata at {} declares id '{}' instead of '{id}'",
                meta_path.display(),
                snapshot.id
            )));
        }
        Ok(snapshot)
    }

    /// Reads snapshot `id` for a read-only preview, verifying the stored copy
    /// against its recorded SHA-256 and size first.
    ///
    /// Never writes or modifies anything.
    pub fn read_snapshot_bytes(&self, id: &str) -> Result<(BackupSnapshot, Vec<u8>), AppError> {
        validate_backup_id(id)?;
        let snapshot = self.read_snapshot(id)?;

        let content_path = self.content_path(id);
        let bytes = fs::read(&content_path).map_err(|err| map_io_err(&content_path, err))?;
        let actual_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let actual_sha256 = sha256_hex(&bytes);
        if actual_size != snapshot.size_bytes || actual_sha256 != snapshot.sha256 {
            return Err(AppError::BackupFailed(format!(
                "backup {} is corrupt (hash or size mismatch); refusing to preview it",
                content_path.display()
            )));
        }
        Ok((snapshot, bytes))
    }

    /// Lists all readable snapshots, newest first. Missing backups directory means
    /// no backups; unreadable or corrupt entries are skipped rather than failing
    /// the whole listing.
    pub fn list_backups(&self) -> Result<Vec<BackupSnapshot>, AppError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(map_io_err(&self.dir, err)),
        };

        let mut snapshots = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|err| map_io_err(&self.dir, err))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some(BACKUP_META_EXT) {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(snapshot) = self.read_snapshot(id) else {
                continue;
            };
            let Ok(content_meta) = fs::metadata(self.content_path(id)) else {
                continue;
            };
            if content_meta.len() != snapshot.size_bytes {
                continue;
            }
            snapshots.push(snapshot);
        }

        snapshots.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(snapshots)
    }

    /// Restores snapshot `id` over its original path.
    ///
    /// Safety behavior:
    /// - the snapshot bytes are re-hashed and verified before anything is written;
    /// - an existing current file is backed up first, and the restore aborts if
    ///   that safety backup fails;
    /// - the restore is written atomically (temp file + sync + rename) and the
    ///   result is re-read and verified.
    ///
    /// Never elevates privileges.
    pub fn restore_backup(&self, id: &str) -> Result<RestoreResult, AppError> {
        validate_backup_id(id)?;
        let snapshot = self.read_snapshot(id)?;

        let content_path = self.content_path(id);
        let backup_bytes = fs::read(&content_path).map_err(|err| map_io_err(&content_path, err))?;
        let actual_sha256 = sha256_hex(&backup_bytes);
        if actual_sha256 != snapshot.sha256
            || u64::try_from(backup_bytes.len()).unwrap_or(u64::MAX) != snapshot.size_bytes
        {
            return Err(AppError::BackupFailed(format!(
                "backup {} is corrupt (hash or size mismatch); refusing to restore",
                content_path.display()
            )));
        }

        let target_path = resolve_restore_target(&snapshot.original_path)?;

        let safety_backup = match fs::symlink_metadata(&target_path) {
            Ok(_) => Some(
                self.create_backup(&snapshot.original_path, Some("pre-restore safety backup"))?,
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(map_io_err(&snapshot.original_path, err)),
        };

        let existing_permissions = fs::metadata(&target_path).ok().map(|m| m.permissions());
        let intended_permissions = existing_permissions.or_else(|| {
            snapshot
                .permissions
                .map(permissions_from_mode)
        });

        write_bytes_atomic(&target_path, &backup_bytes, intended_permissions.clone())?;

        let restored_bytes =
            fs::read(&target_path).map_err(|err| map_io_err(&target_path, err))?;
        if sha256_hex(&restored_bytes) != snapshot.sha256 {
            return Err(AppError::BackupFailed(format!(
                "restored file {} does not match backup {} after writing",
                target_path.display(),
                snapshot.sha256
            )));
        }

        let permissions_restored = match (&intended_permissions, fs::metadata(&target_path)) {
            (Some(intended), Ok(meta)) => meta.permissions().readonly() == intended.readonly()
                && unix_mode(&meta) == unix_mode_of(intended),
            (None, _) => true,
            (Some(_), Err(_)) => false,
        };

        Ok(RestoreResult {
            path: snapshot.original_path.clone(),
            snapshot,
            safety_backup,
            permissions_restored,
        })
    }
}

fn validate_backup_id(id: &str) -> Result<(), AppError> {
    let valid = !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(AppError::InvalidInput(format!(
            "invalid backup id: {id:?}"
        )))
    }
}

fn resolve_restore_target(path: &Path) -> Result<PathBuf, AppError> {
    if path.as_os_str().is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }

    let target_path = match fs::symlink_metadata(path) {
        Ok(sym_meta) if sym_meta.file_type().is_symlink() => {
            fs::canonicalize(path).map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => AppError::InvalidInput(format!(
                    "cannot restore through broken symlink: {}",
                    path.display()
                )),
                _ => map_io_err(path, err),
            })?
        }
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(map_io_err(path, err)),
    };

    if target_path.file_name().is_none() {
        return Err(AppError::InvalidInput(format!(
            "restore target has no file name: {}",
            target_path.display()
        )));
    }

    Ok(target_path)
}

fn write_bytes_atomic(
    target_path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), AppError> {
    let parent_dir = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput(format!(
                "restore target has no parent directory: {}",
                target_path.display()
            ))
        })?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path =
        parent_dir.join(format!(".sysdeck-restore.tmp.{}.{nanos}", std::process::id()));

    let result = (|| -> Result<(), AppError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|err| map_io_err(&tmp_path, err))?;
        file.write_all(bytes)
            .map_err(|err| map_io_err(&tmp_path, err))?;
        file.sync_all().map_err(|err| map_io_err(&tmp_path, err))?;
        drop(file);

        if let Some(perms) = permissions {
            fs::set_permissions(&tmp_path, perms).map_err(|err| map_io_err(&tmp_path, err))?;
        }

        fs::rename(&tmp_path, target_path).map_err(|err| map_io_err(target_path, err))?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

fn unique_id_base() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let secs = unix_now_secs();
    let subsec_nanos = nanos % 1_000_000_000;
    format!("{secs}-{subsec_nanos:09}-{}", std::process::id())
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// UTC timestamp formatted as `YYYY-MM-DDTHH:MM:SSZ` without external date crates.
fn iso8601_utc(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    )
}

/// Converts days since 1970-01-01 to a proleptic Gregorian `(year, month, day)`.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(unix)]
fn unix_mode(meta: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn unix_mode(_meta: &fs::Metadata) -> Option<u32> {
    None
}

#[cfg(unix)]
fn unix_mode_of(perms: &fs::Permissions) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(perms.mode() & 0o7777)
}

#[cfg(not(unix))]
fn unix_mode_of(_perms: &fs::Permissions) -> Option<u32> {
    None
}

#[cfg(unix)]
fn permissions_from_mode(mode: u32) -> fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    fs::Permissions::from_mode(mode)
}

#[cfg(not(unix))]
fn permissions_from_mode(_mode: u32) -> fs::Permissions {
    fs::Permissions::readonly()
}

fn map_io_err(path: &Path, err: std::io::Error) -> AppError {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => AppError::PermissionDenied(format!(
            "{} ({err}). SysDeck does not elevate privileges automatically.",
            path.display()
        )),
        std::io::ErrorKind::NotFound => AppError::NotFound(path.display().to_string()),
        _ => AppError::Io(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sysdeck-backup-{name}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn iso8601_formats_known_instants() {
        assert_eq!(iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601_utc(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(iso8601_utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn creates_verified_backup_with_contents_hash_size_and_label() {
        let root = temp_dir("create");
        let source = root.join("hyprland.conf");
        let content = b"monitor = , preferred, auto, 1\nbind = SUPER, Q, killactive\n";
        fs::write(&source, content).unwrap();
        let store = BackupStore::new(root.join("backups"));

        let snapshot = store.create_backup(&source, Some("unit test")).expect("backup");

        assert_eq!(snapshot.original_path, source);
        assert_eq!(snapshot.sha256, sha256_hex(content));
        assert_eq!(snapshot.size_bytes, content.len() as u64);
        assert_eq!(snapshot.label.as_deref(), Some("unit test"));
        assert!(snapshot.created_at.ends_with('Z'));
        assert!(store.content_path(&snapshot.id).is_file());
        assert_eq!(
            fs::read(store.content_path(&snapshot.id)).unwrap(),
            content,
            "backup must preserve exact bytes"
        );
        assert_eq!(store.list_backups().unwrap(), vec![snapshot.clone()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn backup_records_and_preserves_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("perms");
        let source = root.join("secret.conf");
        fs::write(&source, b"token = 1\n").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o640)).unwrap();
        let store = BackupStore::new(root.join("backups"));

        let snapshot = store.create_backup(&source, None).expect("backup");
        assert_eq!(snapshot.permissions, Some(0o640));
        let backup_mode =
            fs::metadata(store.content_path(&snapshot.id)).unwrap().permissions().mode() & 0o7777;
        assert_eq!(backup_mode, 0o640);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn never_overwrites_an_existing_backup_on_collision() {
        let root = temp_dir("collision");
        let source = root.join("config.nix");
        fs::write(&source, b"version-one\n").unwrap();
        let store = BackupStore::new(root.join("backups"));
        fs::create_dir_all(store.dir()).unwrap();

        // A pre-existing snapshot with the id we are about to request.
        fs::write(store.content_path("fixed-id"), b"do-not-touch").unwrap();
        fs::write(
            store.meta_path("fixed-id"),
            br#"{"id":"fixed-id","createdAt":"tampered","originalPath":"/x","sha256":"x","label":null,"sizeBytes":12,"permissions":null}"#,
        )
        .unwrap();

        let snapshot = store
            .create_backup_with_candidate(&source, None, Some("fixed-id"))
            .expect("backup should find a unique name");

        assert_ne!(snapshot.id, "fixed-id");
        assert!(snapshot.id.starts_with("fixed-id-"));
        assert_eq!(
            fs::read(store.content_path("fixed-id")).unwrap(),
            b"do-not-touch",
            "pre-existing backup must remain untouched"
        );
        assert_eq!(
            fs::read(store.content_path(&snapshot.id)).unwrap(),
            b"version-one\n"
        );

        // A second identical request must also allocate a fresh name.
        let second = store
            .create_backup_with_candidate(&source, None, Some("fixed-id"))
            .expect("second backup");
        assert_ne!(second.id, snapshot.id);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_missing_source_and_directories() {
        let root = temp_dir("reject");
        let store = BackupStore::new(root.join("backups"));

        let err = store
            .create_backup(&root.join("missing.conf"), None)
            .expect_err("missing file must fail");
        assert!(matches!(err, AppError::NotFound(_)), "got {err:?}");

        let err = store
            .create_backup(&root, None)
            .expect_err("directory must fail");
        assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_backs_up_current_file_then_restores_previous_contents() {
        let root = temp_dir("restore");
        let source = root.join("settings.toml");
        fs::write(&source, b"value = 1\n").unwrap();
        let store = BackupStore::new(root.join("backups"));

        let first = store.create_backup(&source, Some("v1")).expect("v1 backup");
        fs::write(&source, b"value = 2\n").unwrap();

        let result = store.restore_backup(&first.id).expect("restore");

        assert_eq!(result.path, source);
        assert_eq!(result.snapshot, first);
        assert_eq!(fs::read_to_string(&source).unwrap(), "value = 1\n");
        assert!(result.permissions_restored);

        let safety = result.safety_backup.expect("current file must be backed up");
        assert_eq!(safety.label.as_deref(), Some("pre-restore safety backup"));
        assert_eq!(
            fs::read(store.content_path(&safety.id)).unwrap(),
            b"value = 2\n",
            "safety backup must capture the pre-restore contents"
        );

        let listed = store.list_backups().unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|s| s.id == safety.id));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_of_corrupt_backup_leaves_target_untouched() {
        let root = temp_dir("corrupt");
        let source = root.join("hyprlock.conf");
        fs::write(&source, b"original\n").unwrap();
        let store = BackupStore::new(root.join("backups"));
        let snapshot = store.create_backup(&source, None).expect("backup");

        fs::write(store.content_path(&snapshot.id), b"tampered\n").unwrap();
        let err = store
            .restore_backup(&snapshot.id)
            .expect_err("corrupt backup must be refused");
        assert!(matches!(err, AppError::BackupFailed(_)), "got {err:?}");
        assert_eq!(fs::read_to_string(&source).unwrap(), "original\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn restore_fails_safely_when_current_file_cannot_be_backed_up() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("restore-fail");
        let source = root.join("app.conf");
        fs::write(&source, b"old\n").unwrap();
        let store = BackupStore::new(root.join("backups"));
        let snapshot = store.create_backup(&source, None).expect("backup");

        fs::write(&source, b"current\n").unwrap();
        // The snapshot metadata stays readable, but no new safety backup can be written.
        fs::set_permissions(store.dir(), fs::Permissions::from_mode(0o555)).unwrap();

        let err = store
            .restore_backup(&snapshot.id)
            .expect_err("restore must abort if the safety backup fails");
        let _ = fs::set_permissions(store.dir(), fs::Permissions::from_mode(0o755));
        assert!(
            matches!(err, AppError::PermissionDenied(_)),
            "got {err:?}"
        );
        assert_eq!(
            fs::read_to_string(&source).unwrap(),
            "current\n",
            "target must not be modified when the safety backup fails"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_of_missing_target_creates_file() {
        let root = temp_dir("restore-new");
        let source = root.join("flake.nix");
        fs::write(&source, b"{ }\n").unwrap();
        let store = BackupStore::new(root.join("backups"));
        let snapshot = store.create_backup(&source, None).expect("backup");
        fs::remove_file(&source).unwrap();

        let result = store.restore_backup(&snapshot.id).expect("restore");
        assert!(result.safety_backup.is_none());
        assert_eq!(fs::read_to_string(&source).unwrap(), "{ }\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_rejects_unknown_and_unsafe_ids() {
        let root = temp_dir("ids");
        let store = BackupStore::new(root.join("backups"));

        let err = store.restore_backup("does-not-exist").expect_err("unknown id");
        assert!(matches!(err, AppError::NotFound(_)), "got {err:?}");

        for id in ["", "..", "../escape", "a/b", "a\\b"] {
            let err = store.restore_backup(id).expect_err("unsafe id");
            assert!(
                matches!(err, AppError::InvalidInput(_)),
                "id {id:?} got {err:?}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_snapshot_bytes_for_preview_and_refuses_tampering() {
        let root = temp_dir("read-bytes");
        let source = root.join("hypridle.conf");
        fs::write(&source, b"timeout = 300\n").unwrap();
        let store = BackupStore::new(root.join("backups"));
        let snapshot = store.create_backup(&source, None).expect("backup");

        let (read, bytes) = store.read_snapshot_bytes(&snapshot.id).expect("read");
        assert_eq!(read, snapshot);
        assert_eq!(bytes, b"timeout = 300\n");

        fs::write(store.content_path(&snapshot.id), b"timeout = 999\n").unwrap();
        let err = store
            .read_snapshot_bytes(&snapshot.id)
            .expect_err("tampered snapshot must be refused");
        assert!(matches!(err, AppError::BackupFailed(_)), "got {err:?}");

        let err = store
            .read_snapshot_bytes("../escape")
            .expect_err("unsafe id must be refused");
        assert!(matches!(err, AppError::InvalidInput(_)), "got {err:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn list_skips_corrupt_metadata_and_orders_newest_first() {
        let root = temp_dir("list");
        let source = root.join("a.conf");
        fs::write(&source, b"a\n").unwrap();
        let store = BackupStore::new(root.join("backups"));
        let first = store.create_backup(&source, None).expect("first");

        // Give the second snapshot a later deterministic timestamp.
        let second = BackupSnapshot {
            id: "zzz-later".to_string(),
            created_at: "9999-01-01T00:00:00Z".to_string(),
            original_path: source.clone(),
            sha256: sha256_hex(b"b\n"),
            label: None,
            size_bytes: 2,
            permissions: None,
        };
        fs::write(store.content_path("zzz-later"), b"b\n").unwrap();
        fs::write(
            store.meta_path("zzz-later"),
            serde_json::to_string(&second).unwrap(),
        )
        .unwrap();

        // Corrupt sidecar must be skipped, not fail the listing.
        fs::write(store.meta_path("broken"),b"not json").unwrap();

        let listed = store.list_backups().expect("list");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, "zzz-later");
        assert_eq!(listed[1].id, first.id);

        let _ = fs::remove_dir_all(&root);
    }
}
