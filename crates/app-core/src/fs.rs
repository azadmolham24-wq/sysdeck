use std::cmp::Ordering;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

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

/// Detected text encoding for an editor buffer.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TextEncoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Latin1,
}

/// Detected line-ending style for an editor buffer.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
    Cr,
    Mixed,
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
    pub encoding: TextEncoding,
    pub line_ending: LineEnding,
    pub warnings: Vec<String>,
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

fn is_binary_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if bytes.contains(&0) {
        return true;
    }
    let sample = &bytes[..bytes.len().min(8192)];
    let control_count = sample
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B))
        .count();
    control_count * 10 > sample.len()
}

fn decode_bytes_for_editor(
    path: &Path,
    bytes: &[u8],
) -> Result<(String, TextEncoding, Vec<String>), AppError> {
    let mut warnings = Vec::new();

    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let rest = &bytes[3..];
        if is_binary_bytes(rest) {
            return Err(AppError::InvalidInput(format!(
                "binary file cannot be opened in text editor: {}",
                path.display()
            )));
        }
        if let Ok(s) = std::str::from_utf8(rest) {
            return Ok((s.to_string(), TextEncoding::Utf8Bom, warnings));
        }
    }

    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len().is_multiple_of(2) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        if let Ok(s) = String::from_utf16(&units) {
            if !s.contains('\0') {
                return Ok((s, TextEncoding::Utf16Le, warnings));
            }
        }
    }

    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len().is_multiple_of(2) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        if let Ok(s) = String::from_utf16(&units) {
            if !s.contains('\0') {
                return Ok((s, TextEncoding::Utf16Be, warnings));
            }
        }
    }

    if let Ok(s) = std::str::from_utf8(bytes) {
        if is_binary_bytes(bytes) {
            return Err(AppError::InvalidInput(format!(
                "binary file cannot be opened in text editor: {}",
                path.display()
            )));
        }
        return Ok((s.to_string(), TextEncoding::Utf8, warnings));
    }

    if is_binary_bytes(bytes) {
        return Err(AppError::InvalidInput(format!(
            "binary file cannot be opened in text editor: {}",
            path.display()
        )));
    }

    let decoded: String = bytes.iter().map(|&b| b as char).collect();
    warnings.push(
        "Non-UTF-8 encoding detected; opened as ISO-8859-1 (Latin-1). Verify before saving."
            .to_string(),
    );
    Ok((decoded, TextEncoding::Latin1, warnings))
}

fn detect_line_ending(text: &str) -> (LineEnding, Option<String>) {
    let mut has_crlf = false;
    let mut has_lf = false;
    let mut has_cr = false;

    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    has_crlf = true;
                    i += 2;
                    continue;
                }
                has_cr = true;
            }
            b'\n' => has_lf = true,
            _ => {}
        }
        i += 1;
    }

    let kinds = usize::from(has_crlf) + usize::from(has_lf) + usize::from(has_cr);
    if kinds > 1 {
        (
            LineEnding::Mixed,
            Some("Mixed line endings detected; normalized to LF in the editor.".to_string()),
        )
    } else if has_crlf {
        (LineEnding::CrLf, None)
    } else if has_cr {
        (LineEnding::Cr, None)
    } else {
        (LineEnding::Lf, None)
    }
}

pub(crate) fn normalize_line_endings_to_lf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Decodes in-memory file bytes for a read-only diff preview.
///
/// Uses the same encoding detection as the editor so both sides of a diff are
/// compared as text, and normalizes line endings to LF. Nothing on disk is read
/// or written beyond the bytes the caller already supplied.
pub fn decode_for_diff_preview(
    path: &Path,
    bytes: &[u8],
) -> Result<(String, TextEncoding, Vec<String>), AppError> {
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > MAX_READ_FILE_BYTES {
        return Err(AppError::InvalidInput(format!(
            "file exceeds {MAX_READ_FILE_BYTES} byte preview limit ({size} bytes)"
        )));
    }

    let (decoded, encoding, mut warnings) = decode_bytes_for_editor(path, bytes)?;
    let (_, line_ending_warning) = detect_line_ending(&decoded);
    if let Some(warning) = line_ending_warning {
        warnings.push(warning);
    }
    Ok((normalize_line_endings_to_lf(&decoded), encoding, warnings))
}

/// Reads a text file for the editor without modifying anything on disk, detecting encoding and line endings.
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
    let (decoded, encoding, mut warnings) = decode_bytes_for_editor(path, &bytes)?;
    let (line_ending, le_warning) = detect_line_ending(&decoded);
    if let Some(w) = le_warning {
        warnings.push(w);
    }
    let content = normalize_line_endings_to_lf(&decoded);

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
        encoding,
        line_ending,
        warnings,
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
        fs::write(&bin, [0x00, 0x01, 0xfe, 0xff]).unwrap();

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

    #[test]
    fn detects_encodings_line_endings_and_warns_on_non_utf8() {
        let root = temp_dir("encoding");

        let bom = root.join("bom.txt");
        fs::write(&bom, b"\xEF\xBB\xBFhello\r\nworld\r\n").unwrap();
        let loaded_bom = read_file_for_editor(&bom).expect("UTF-8 BOM should load");
        assert_eq!(loaded_bom.encoding, TextEncoding::Utf8Bom);
        assert_eq!(loaded_bom.line_ending, LineEnding::CrLf);
        assert_eq!(loaded_bom.content, "hello\nworld\n");
        assert!(loaded_bom.warnings.is_empty());

        let u16le = root.join("u16le.txt");
        fs::write(&u16le, [0xFF, 0xFE, b'A', 0, b'\r', 0, b'B', 0]).unwrap();
        let loaded_u16le = read_file_for_editor(&u16le).expect("UTF-16 LE should load");
        assert_eq!(loaded_u16le.encoding, TextEncoding::Utf16Le);
        assert_eq!(loaded_u16le.line_ending, LineEnding::Cr);
        assert_eq!(loaded_u16le.content, "A\nB");

        let latin1 = root.join("latin1.txt");
        fs::write(&latin1, b"caf\xe9\nna\xefve\r\n").unwrap();
        let loaded_latin1 = read_file_for_editor(&latin1).expect("Latin-1 should load with warning");
        assert_eq!(loaded_latin1.encoding, TextEncoding::Latin1);
        assert_eq!(loaded_latin1.line_ending, LineEnding::Mixed);
        assert_eq!(loaded_latin1.content, "café\nnaïve\n");
        assert_eq!(loaded_latin1.warnings.len(), 2);

        let _ = fs::remove_dir_all(&root);
    }
}
