use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::backup::BackupStore;
use crate::fs::{format_permissions, modified_secs, LineEnding, TextEncoding};
use crate::models::{AppError, BackupSnapshot};

/// Metadata returned after a successful editor save or save-as operation.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SaveFileResult {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified_unix_secs: Option<u64>,
    pub permissions: String,
    pub preserved_permissions: bool,
    pub encoding: TextEncoding,
    pub line_ending: LineEnding,
    /// Verified pre-save snapshot of the previous file contents (absent for new files).
    pub backup: Option<BackupSnapshot>,
}

fn apply_line_ending(content: &str, line_ending: LineEnding) -> String {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    match line_ending {
        LineEnding::Lf | LineEnding::Mixed => normalized,
        LineEnding::CrLf => normalized.replace('\n', "\r\n"),
        LineEnding::Cr => normalized.replace('\n', "\r"),
    }
}

fn encode_for_save(text: &str, encoding: TextEncoding) -> Result<Vec<u8>, AppError> {
    match encoding {
        TextEncoding::Utf8 => Ok(text.as_bytes().to_vec()),
        TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(3 + text.len());
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(text.as_bytes());
            Ok(out)
        }
        TextEncoding::Utf16Le => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFF, 0xFE]);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            Ok(out)
        }
        TextEncoding::Utf16Be => {
            let mut out = Vec::with_capacity(2 + text.len() * 2);
            out.extend_from_slice(&[0xFE, 0xFF]);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            Ok(out)
        }
        TextEncoding::Latin1 => {
            let mut out = Vec::with_capacity(text.len());
            for ch in text.chars() {
                let code = ch as u32;
                if code > 0xFF {
                    return Err(AppError::InvalidInput(format!(
                        "character '{ch}' cannot be encoded in ISO-8859-1 without data loss; use Save As or convert to UTF-8"
                    )));
                }
                out.push(code as u8);
            }
            Ok(out)
        }
    }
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

fn resolve_save_target(path: &Path) -> Result<(PathBuf, PathBuf), AppError> {
    if path.as_os_str().is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }

    let target_path = match fs::symlink_metadata(path) {
        Ok(sym_meta) if sym_meta.file_type().is_symlink() => {
            fs::canonicalize(path).map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => AppError::InvalidInput(format!(
                    "cannot write to broken symlink: {}",
                    path.display()
                )),
                _ => map_io_err(path, err),
            })?
        }
        Ok(_) => path.to_path_buf(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(err) => return Err(map_io_err(path, err)),
    };

    let parent_dir = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput(format!(
                "target path has no parent directory: {}",
                target_path.display()
            ))
        })?
        .to_path_buf();

    Ok((target_path, parent_dir))
}

/// Atomically writes text to `path`, preserving existing file permissions, encoding, and line endings where practical.
///
/// When overwriting an existing file, a verified snapshot is created in `backup_store`
/// **before** anything touches the target. If that backup fails, the save is aborted and
/// the original file is left untouched. New files have nothing to back up.
///
/// Never elevates privileges. Permission failures return [`AppError::PermissionDenied`] and leave
/// any existing file untouched.
pub fn save_file(
    path: &Path,
    content: &str,
    encoding: TextEncoding,
    line_ending: LineEnding,
    backup_store: &BackupStore,
) -> Result<SaveFileResult, AppError> {
    let text_with_line_endings = apply_line_ending(content, line_ending);
    let encoded_bytes = encode_for_save(&text_with_line_endings, encoding)?;
    let (target_path, parent_dir) = resolve_save_target(path)?;

    let existing_permissions = match fs::metadata(&target_path) {
        Ok(meta) => {
            if meta.is_dir() {
                return Err(AppError::InvalidInput(format!(
                    "cannot overwrite directory: {}",
                    target_path.display()
                )));
            }
            let perms = meta.permissions();
            if perms.readonly() {
                return Err(AppError::PermissionDenied(format!(
                    "{} is read-only. SysDeck does not elevate privileges automatically.",
                    target_path.display()
                )));
            }
            Some(perms)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(map_io_err(&target_path, err)),
    };

    // Required safety step: snapshot the current bytes and abort if verification fails.
    let backup = match &existing_permissions {
        Some(_) => Some(backup_store.create_backup(&target_path, Some("pre-save backup"))?),
        None => None,
    };

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent_dir.join(format!(".sysdeck-edit.tmp.{}.{nanos}", std::process::id()));

    let mut preserved_permissions = false;
    let write_res = (|| -> Result<(), AppError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .map_err(|err| map_io_err(&target_path, err))?;

        file.write_all(&encoded_bytes)
            .map_err(|err| map_io_err(&target_path, err))?;
        file.sync_all().map_err(|err| map_io_err(&target_path, err))?;
        drop(file);

        if let Some(perms) = existing_permissions {
            fs::set_permissions(&tmp_path, perms)
                .map_err(|err| map_io_err(&target_path, err))?;
            preserved_permissions = true;
        }

        fs::rename(&tmp_path, &target_path).map_err(|err| map_io_err(&target_path, err))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    let saved_meta = fs::metadata(&target_path).map_err(|err| map_io_err(&target_path, err))?;
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    Ok(SaveFileResult {
        path: path.to_path_buf(),
        name,
        size: saved_meta.len(),
        modified_unix_secs: modified_secs(&saved_meta),
        permissions: format_permissions(&saved_meta),
        preserved_permissions,
        encoding,
        line_ending,
        backup,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sysdeck-editor-{name}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn temp_store(root: &Path) -> BackupStore {
        BackupStore::new(root.join("backups"))
    }

    #[test]
    fn saves_new_file_and_returns_metadata() {
        let root = temp_dir("save-new");
        let file_path = root.join("hello.conf");
        let store = temp_store(&root);

        let res = save_file(
            &file_path,
            "bind = SUPER, Q, killactive\n",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect("saving new file should succeed");
        assert!(res.backup.is_none(), "a new file has nothing to back up");
        assert_eq!(res.path, file_path);
        assert_eq!(res.name, "hello.conf");
        assert!(!res.preserved_permissions);
        assert_eq!(
            fs::read_to_string(&file_path).unwrap(),
            "bind = SUPER, Q, killactive\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn preserves_existing_file_permissions_on_save() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("preserve-perms");
        let file_path = root.join("script.sh");
        fs::write(&file_path, "#!/bin/sh\necho old\n").unwrap();
        fs::set_permissions(&file_path, fs::Permissions::from_mode(0o750)).unwrap();
        let store = temp_store(&root);

        let res = save_file(
            &file_path,
            "#!/bin/sh\necho new\n",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect("saving writable file should succeed");
        assert!(res.preserved_permissions);
        let backup_id = res.backup.expect("backup").id;
        assert_eq!(
            fs::read(store.dir().join(format!("{backup_id}.bak"))).unwrap(),
            b"#!/bin/sh\necho old\n",
            "backup must hold the pre-save contents"
        );

        let mode = fs::metadata(&file_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o750);
        assert_eq!(
            fs::read_to_string(&file_path).unwrap(),
            "#!/bin/sh\necho new\n"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_readonly_file_without_modifying_contents() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("readonly");
        let file_path = root.join("locked.nix");
        fs::write(&file_path, "{ original = true; }\n").unwrap();
        fs::set_permissions(&file_path, fs::Permissions::from_mode(0o444)).unwrap();
        let store = temp_store(&root);

        let err = save_file(
            &file_path,
            "{ modified = true; }\n",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect_err("saving readonly file must fail");
        assert!(
            matches!(err, AppError::PermissionDenied(_)),
            "expected PermissionDenied, got {err:?}"
        );
        assert_eq!(
            fs::read_to_string(&file_path).unwrap(),
            "{ original = true; }\n"
        );

        let _ = fs::set_permissions(&file_path, fs::Permissions::from_mode(0o644));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_writable_directory_without_temp_leftovers() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("locked-dir");
        let file_path = root.join("config.txt");
        fs::write(&file_path, "initial\n").unwrap();
        let store = temp_store(&root);
        fs::create_dir_all(store.dir()).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();

        let err = save_file(
            &file_path,
            "updated\n",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect_err("saving inside chmod 555 dir must fail");
        let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o755));

        assert!(
            matches!(err, AppError::PermissionDenied(_)),
            "expected PermissionDenied, got {err:?}"
        );
        assert_eq!(fs::read_to_string(&file_path).unwrap(), "initial\n");
        let leftovers: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".sysdeck-edit.tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "no leftover temp files should remain: {leftovers:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_directory_target() {
        let root = temp_dir("dir-target");
        let store = temp_store(&root);
        let err = save_file(
            &root,
            "content",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect_err("saving to directory must fail");
        assert!(matches!(err, AppError::InvalidInput(_)));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn saves_through_valid_symlink_without_breaking_link() {
        use std::os::unix::fs::symlink;

        let root = temp_dir("symlink-save");
        let real_path = root.join("real.conf");
        let link_path = root.join("link.conf");
        fs::write(&real_path, "old\n").unwrap();
        symlink(&real_path, &link_path).unwrap();
        let store = temp_store(&root);

        let res = save_file(
            &link_path,
            "new\n",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect("saving through symlink should work");
        let backup_id = res.backup.expect("backup").id;
        assert_eq!(
            fs::read(store.dir().join(format!("{backup_id}.bak"))).unwrap(),
            b"old\n"
        );
        assert_eq!(res.path, link_path);
        assert!(fs::symlink_metadata(&link_path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(&real_path).unwrap(), "new\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn aborts_save_without_touching_file_when_backup_fails() {
        let root = temp_dir("backup-fail");
        let file_path = root.join("config.conf");
        fs::write(&file_path, "original\n").unwrap();

        // A regular file where the backups directory should be makes backup creation fail.
        let store_dir = root.join("backups");
        fs::write(&store_dir, b"not a directory").unwrap();
        let store = BackupStore::new(&store_dir);

        let err = save_file(
            &file_path,
            "changed\n",
            TextEncoding::Utf8,
            LineEnding::Lf,
            &store,
        )
        .expect_err("save must abort when the backup fails");
        assert!(
            matches!(err, AppError::Io(_) | AppError::BackupFailed(_)),
            "got {err:?}"
        );
        assert_eq!(
            fs::read_to_string(&file_path).unwrap(),
            "original\n",
            "original contents must survive a failed backup"
        );
        assert!(!store_dir.is_dir());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn preserves_crlf_and_bom_encodings_on_save() {
        let root = temp_dir("encoding-le");

        let store = temp_store(&root);
        let crlf_path = root.join("win.conf");
        save_file(
            &crlf_path,
            "a\nb\n",
            TextEncoding::Utf8Bom,
            LineEnding::CrLf,
            &store,
        )
        .expect("save UTF-8 BOM CRLF");
        assert_eq!(
            fs::read(&crlf_path).unwrap(),
            b"\xEF\xBB\xBFa\r\nb\r\n"
        );

        let utf16le_path = root.join("u16le.txt");
        save_file(
            &utf16le_path,
            "hi\n",
            TextEncoding::Utf16Le,
            LineEnding::CrLf,
            &store,
        )
        .expect("save UTF-16 LE");
        assert_eq!(
            fs::read(&utf16le_path).unwrap(),
            vec![0xFF, 0xFE, b'h', 0, b'i', 0, b'\r', 0, b'\n', 0]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_unrepresentable_latin1_characters_without_corrupting_file() {
        let root = temp_dir("latin1-loss");
        let file_path = root.join("legacy.txt");
        fs::write(&file_path, b"caf\xe9\n").unwrap();
        let store = temp_store(&root);

        let err = save_file(
            &file_path,
            "café 🚀\n",
            TextEncoding::Latin1,
            LineEnding::Lf,
            &store,
        )
        .expect_err("non-latin1 char must fail rather than corrupt");
        assert!(matches!(err, AppError::InvalidInput(_)));
        assert_eq!(fs::read(&file_path).unwrap(), b"caf\xe9\n");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saves_mixed_line_endings_as_uniform_lf() {
        // The editor normalizes mixed endings to LF in memory (with a warning);
        // saving a Mixed buffer must therefore write LF, never a mix.
        let root = temp_dir("mixed-le");
        let file_path = root.join("mixed.conf");
        let store = temp_store(&root);

        save_file(
            &file_path,
            "a\r\nb\nc\r\n",
            TextEncoding::Utf8,
            LineEnding::Mixed,
            &store,
        )
        .expect("save mixed line endings");

        assert_eq!(fs::read(&file_path).unwrap(), b"a\nb\nc\n");

        let _ = fs::remove_dir_all(&root);
    }
}
