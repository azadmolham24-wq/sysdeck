use std::cmp::Ordering;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;

use crate::models::AppError;

/// Default maximum number of entries returned for a single directory listing.
pub const DEFAULT_DIR_ENTRY_LIMIT: usize = 500;

/// Maximum file size (2 MiB) allowed when opening a file in the text editor.
pub const MAX_READ_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Filesystem entry classification.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Directory,
    File,
    Symlink,
    BrokenSymlink,
    Other,
}

/// Metadata for a single directory entry.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    pub is_dir: bool,
    pub size: u64,
    pub modified_unix_secs: Option<u64>,
    pub permissions: String,
    pub readable: bool,
    pub symlink_target: Option<PathBuf>,
    pub error: Option<String>,
}

/// Result of browsing a directory.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub entries: Vec<FileEntry>,
    pub truncated: bool,
    pub limit: usize,
    pub warnings: Vec<String>,
}

/// File contents and metadata loaded for the editor workspace.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: PathBuf,
    pub name: String,
    pub content: String,
    pub size: u64,
    pub modified_unix_secs: Option<u64>,
    pub permissions: String,
}

pub(crate) fn format_permissions(meta: &Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        let mut s = String::with_capacity(9);
        for shift in [6, 3, 0] {
            let bits = (mode >> shift) & 0o7;
            s.push(if bits & 0o4 != 0 { 'r' } else { '-' });
            s.push(if bits & 0o2 != 0 { 'w' } else { '-' });
            s.push(if bits & 0o1 != 0 { 'x' } else { '-' });
        }
        format!("{s} ({mode:03o})")
    }
    #[cfg(not(unix))]
    {
        if meta.permissions().readonly() {
            "r--".to_string()
        } else {
            "rw-".to_string()
        }
    }
}

pub(crate) fn modified_secs(meta: &Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}

fn inspect_entry(entry_path: PathBuf, name: String) -> FileEntry {
    let sym_meta = match fs::symlink_metadata(&entry_path) {
        Ok(m) => m,
        Err(err) => {
            return FileEntry {
                name,
                path: entry_path,
                kind: EntryKind::Other,
                is_dir: false,
                size: 0,
                modified_unix_secs: None,
                permissions: "---------".to_string(),
                readable: false,
                symlink_target: None,
                error: Some(err.to_string()),
            };
        }
    };

    if sym_meta.file_type().is_symlink() {
        let symlink_target = fs::read_link(&entry_path).ok();
        return match fs::metadata(&entry_path) {
            Ok(target_meta) => FileEntry {
                name,
                path: entry_path,
                kind: EntryKind::Symlink,
                is_dir: target_meta.is_dir(),
                size: target_meta.len(),
                modified_unix_secs: modified_secs(&target_meta),
                permissions: format_permissions(&target_meta),
                readable: true,
                symlink_target,
                error: None,
            },
            Err(err) => FileEntry {
                name,
                path: entry_path,
                kind: EntryKind::BrokenSymlink,
                is_dir: false,
                size: sym_meta.len(),
                modified_unix_secs: modified_secs(&sym_meta),
                permissions: format_permissions(&sym_meta),
                readable: false,
                symlink_target,
                error: Some(format!("broken symlink: {err}")),
            },
        };
    }

    let kind = if sym_meta.is_dir() {
        EntryKind::Directory
    } else if sym_meta.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };

    FileEntry {
        name,
        path: entry_path,
        kind,
        is_dir: sym_meta.is_dir(),
        size: sym_meta.len(),
        modified_unix_secs: modified_secs(&sym_meta),
        permissions: format_permissions(&sym_meta),
        readable: true,
        symlink_target: None,
        error: None,
    }
}

/// Lists a directory read-only, handling permission errors, symlinks, and huge directories.
pub fn list_directory(path: &Path, limit: Option<usize>) -> Result<DirectoryListing, AppError> {
    let max_entries = limit.unwrap_or(DEFAULT_DIR_ENTRY_LIMIT).max(1);

    let meta = fs::metadata(path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => AppError::NotFound(path.display().to_string()),
        _ => AppError::Io(err),
    })?;

    if !meta.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "not a directory: {}",
            path.display()
        )));
    }

    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = canonical.parent().map(Path::to_path_buf);

    let read_dir = fs::read_dir(&canonical)?;
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut truncated = false;
    let mut read_errors = 0usize;

    for item in read_dir {
        match item {
            Ok(dir_entry) => {
                if entries.len() >= max_entries {
                    truncated = true;
                    break;
                }
                let name = dir_entry.file_name().to_string_lossy().into_owned();
                entries.push(inspect_entry(dir_entry.path(), name));
            }
            Err(_) => {
                read_errors += 1;
            }
        }
    }

    if truncated {
        warnings.push(format!(
            "Directory listing truncated at {max_entries} entries."
        ));
    }
    if read_errors > 0 {
        warnings.push(format!(
            "Skipped {read_errors} unreadable directory entr{}.",
            if read_errors == 1 { "y" } else { "ies" }
        ));
    }

    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    Ok(DirectoryListing {
        path: canonical,
        parent,
        entries,
        truncated,
        limit: max_entries,
        warnings,
    })
}

/// Reads a UTF-8 text file for the editor without modifying anything on disk.
pub fn read_file_for_editor(path: &Path) -> Result<FileContent, AppError> {
    let meta = fs::metadata(path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => AppError::NotFound(path.display().to_string()),
        _ => AppError::Io(err),
    })?;

    if meta.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "cannot open directory as file: {}",
            path.display()
        )));
    }

    if meta.len() > MAX_READ_FILE_BYTES {
        return Err(AppError::InvalidInput(format!(
            "file exceeds {MAX_READ_FILE_BYTES} byte preview limit ({} bytes)",
            meta.len()
        )));
    }

    let bytes = fs::read(path)?;
    let content = String::from_utf8(bytes).map_err(|_| {
        AppError::InvalidInput(format!(
            "binary or non-UTF-8 file cannot be opened in text editor: {}",
            path.display()
        ))
    })?;

    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    Ok(FileContent {
        path: path.to_path_buf(),
        name,
        content,
        size: meta.len(),
        modified_unix_secs: modified_secs(&meta),
        permissions: format_permissions(&meta),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sysdeck-fs-{name}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn lists_directories_first_with_metadata() {
        let root = temp_dir("metadata");
        fs::create_dir_all(root.join("zeta-dir")).unwrap();
        fs::write(root.join("alpha.txt"), "hello").unwrap();

        let listing = list_directory(&root, None).expect("list should succeed");
        assert!(!listing.truncated);
        assert_eq!(listing.entries.len(), 2);
        assert_eq!(listing.entries[0].name, "zeta-dir");
        assert_eq!(listing.entries[0].kind, EntryKind::Directory);
        assert!(listing.entries[0].is_dir);

        assert_eq!(listing.entries[1].name, "alpha.txt");
        assert_eq!(listing.entries[1].kind, EntryKind::File);
        assert_eq!(listing.entries[1].size, 5);
        assert!(listing.entries[1].modified_unix_secs.is_some());
        assert!(!listing.entries[1].permissions.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn handles_valid_and_broken_symlinks_gracefully() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("symlinks");
        let target_file = root.join("real.txt");
        fs::write(&target_file, "real content").unwrap();

        let valid_link = root.join("good-link");
        symlink(&target_file, &valid_link).unwrap();

        let broken_link = root.join("dead-link");
        symlink(root.join("does-not-exist"), &broken_link).unwrap();

        let listing = list_directory(&root, None).expect("list should succeed");
        let good = listing
            .entries
            .iter()
            .find(|e| e.name == "good-link")
            .expect("good-link");
        assert_eq!(good.kind, EntryKind::Symlink);
        assert!(good.readable);
        assert_eq!(good.symlink_target.as_deref(), Some(target_file.as_path()));

        let dead = listing
            .entries
            .iter()
            .find(|e| e.name == "dead-link")
            .expect("dead-link");
        assert_eq!(dead.kind, EntryKind::BrokenSymlink);
        assert!(!dead.readable);
        assert!(dead.error.as_deref().is_some_and(|m| m.contains("broken")));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn handles_inaccessible_directory_gracefully() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("inaccessible");
        let locked = root.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let res = list_directory(&locked, None);
        // Restore permissions before cleanup regardless of assertion.
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));

        assert!(
            matches!(res, Err(AppError::Io(_))),
            "expected AppError::Io for chmod 000 directory, got {res:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn truncates_huge_directory_at_limit() {
        let root = temp_dir("huge");
        for i in 0..25 {
            fs::write(root.join(format!("file-{i:02}.txt")), "x").unwrap();
        }

        let listing = list_directory(&root, Some(10)).expect("list should succeed");
        assert!(listing.truncated);
        assert_eq!(listing.entries.len(), 10);
        assert_eq!(listing.limit, 10);
        assert!(!listing.warnings.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_utf8_file_and_rejects_binary_or_directory() {
        let root = temp_dir("read");
        let txt = root.join("note.txt");
        fs::write(&txt, "line1\nline2").unwrap();

        let bin = root.join("data.bin");
        fs::write(&bin, [0xff, 0xfe, 0x00, 0x01]).unwrap();

        let loaded = read_file_for_editor(&txt).expect("text file should load");
        assert_eq!(loaded.name, "note.txt");
        assert_eq!(loaded.content, "line1\nline2");

        assert!(matches!(
            read_file_for_editor(&bin),
            Err(AppError::InvalidInput(_))
        ));
        assert!(matches!(
            read_file_for_editor(&root),
            Err(AppError::InvalidInput(_))
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
