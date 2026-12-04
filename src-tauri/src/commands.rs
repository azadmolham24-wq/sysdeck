use std::path::PathBuf;

use app_core::{
    decode_for_diff_preview, list_directory as core_list_directory, read_file_for_editor,
    save_file as core_save_file, test_configurations, AppError, AppPaths, AppSettings,
    BackupSnapshot, BackupStore, DesktopInfo, DiffPreview, DiffSide, DirectoryListing,
    DistroInfo, FileContent, GenerationInfo, LineEnding, RestoreResult, SaveFileResult,
    SettingsLoadResult, TestConfigInput, TestReport, TextEncoding,
};
use desktop_hyprland::HyprlandStatus;
use distro_nixos::{
    NixConfigRoot, OperationRun, PendingOperation, SystemOperation,
};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

use crate::terminal::{TerminalManager, TerminalSessionInfo};
use crate::AppState;

/// Summary of detected distro, desktop, and registered integrations for the UI shell.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSummary {
    pub app_name: String,
    pub version: String,
    pub distros: Vec<DistroInfo>,
    pub desktops: Vec<DesktopInfo>,
}

/// Detects active distributions and desktop environments from the registry.
#[tauri::command]
pub async fn get_environment_summary(
    state: State<'_, AppState>,
) -> Result<EnvironmentSummary, AppError> {
    let mut distros = Vec::new();
    for distro in state.registry.distros() {
        if let Some(info) = distro.detect().await? {
            distros.push(info);
        }
    }

    let mut desktops = Vec::new();
    for desktop in state.registry.desktops() {
        if let Some(info) = desktop.detect().await? {
            desktops.push(info);
        }
    }

    Ok(EnvironmentSummary {
        app_name: env!("CARGO_PKG_NAME").to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        distros,
        desktops,
    })
}

/// Returns resolved XDG config, data, state, backups, and logs paths.
#[tauri::command]
pub fn get_app_paths(state: State<'_, AppState>) -> AppPaths {
    state.paths.clone()
}

/// Loads application settings, falling back to defaults with a user notice on missing/corrupt files.
#[tauri::command]
pub fn load_settings(state: State<'_, AppState>) -> SettingsLoadResult {
    state.paths.load_settings()
}

/// Atomically persists application settings to `settings.json`.
#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: AppSettings) -> Result<(), AppError> {
    state.paths.save_settings(&settings)
}

/// Validates a user-facing path without altering a real filesystem name.
///
/// Paths are used exactly as given: leading and trailing spaces are legal
/// filename characters, so trimming them would make such files unreachable.
fn path_from_input(raw: &str) -> Result<PathBuf, AppError> {
    if raw.trim().is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }
    Ok(PathBuf::from(raw))
}

/// Returns the default starting directory (`$HOME` or `/`) for the file explorer.
#[tauri::command]
pub fn get_initial_browse_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Lists a directory read-only with metadata, symlink status, and huge-dir truncation.
#[tauri::command]
pub fn list_directory(path: String, limit: Option<usize>) -> Result<DirectoryListing, AppError> {
    core_list_directory(&path_from_input(&path)?, limit)
}

/// Reads a UTF-8 file read-only for display in the editor workspace.
#[tauri::command]
pub fn read_file_content(path: String) -> Result<FileContent, AppError> {
    read_file_for_editor(&path_from_input(&path)?)
}

/// Starts an interactive shell session in `cwd` (or `HOME`). Sends no commands by itself.
#[tauri::command]
pub fn create_terminal_session(
    app: tauri::AppHandle,
    manager: State<'_, TerminalManager>,
    cwd: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
) -> Result<TerminalSessionInfo, AppError> {
    manager.create(&app, cwd, cols.unwrap_or(80), rows.unwrap_or(24))
}

/// Forwards user keystrokes to a live terminal session.
#[tauri::command]
pub fn write_terminal(
    manager: State<'_, TerminalManager>,
    session_id: String,
    data: String,
) -> Result<(), AppError> {
    manager.write(&session_id, &data)
}

/// Resizes a live terminal session's PTY.
#[tauri::command]
pub fn resize_terminal(
    manager: State<'_, TerminalManager>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    manager.resize(&session_id, cols, rows)
}

/// Kills and forgets a terminal session.
#[tauri::command]
pub fn close_terminal(
    manager: State<'_, TerminalManager>,
    session_id: String,
) -> Result<(), AppError> {
    manager.close(&session_id)
}

/// Atomically writes text to `path`, preserving permissions, encoding, and line endings where practical.
///
/// Overwriting an existing file first creates a verified backup; if that fails the save is aborted.
#[tauri::command]
pub fn save_file_content(
    state: State<'_, AppState>,
    path: String,
    content: String,
    encoding: Option<TextEncoding>,
    line_ending: Option<LineEnding>,
) -> Result<SaveFileResult, AppError> {
    let target = path_from_input(&path)?;
    let store = BackupStore::new(&state.paths.backups_dir);
    core_save_file(
        &target,
        &content,
        encoding.unwrap_or(TextEncoding::Utf8),
        line_ending.unwrap_or(LineEnding::Lf),
        &store,
    )
}

/// Lists local configuration backups, newest first.
#[tauri::command]
pub fn list_backups(state: State<'_, AppState>) -> Result<Vec<BackupSnapshot>, AppError> {
    BackupStore::new(&state.paths.backups_dir).list_backups()
}

/// Restores a backup after safety-backing up the current file. Destructive; call only after
/// explicit user confirmation in the UI.
#[tauri::command]
pub fn restore_backup(
    state: State<'_, AppState>,
    id: String,
) -> Result<RestoreResult, AppError> {
    BackupStore::new(&state.paths.backups_dir).restore_backup(&id)
}

/// Previews how an editor buffer differs from the file's saved contents.
///
/// Read-only: nothing is written, applied, or reverted.
#[tauri::command]
pub fn diff_editor_buffer(path: String, content: String) -> Result<DiffPreview, AppError> {
    let target = path_from_input(&path)?;

    let base = match read_file_for_editor(&target) {
        Ok(loaded) => DiffSide::new("Saved file on disk", loaded.content, loaded.warnings),
        Err(AppError::NotFound(_)) => DiffSide::new(
            "Not saved yet (empty)",
            "",
            vec!["This buffer has not been saved yet; the saved side is empty.".to_string()],
        ),
        Err(err) => return Err(err),
    };

    Ok(DiffPreview::new(
        target,
        base,
        DiffSide::new("Unsaved editor buffer", content, Vec::new()),
    ))
}

/// Previews a backup snapshot against `content` (an unsaved buffer) or, when omitted,
/// against the file currently saved on disk.
///
/// Read-only: nothing is written, applied, or reverted.
#[tauri::command]
pub fn diff_with_backup(
    state: State<'_, AppState>,
    snapshot_id: String,
    content: Option<String>,
) -> Result<DiffPreview, AppError> {
    let store = BackupStore::new(&state.paths.backups_dir);
    let (snapshot, bytes) = store.read_snapshot_bytes(&snapshot_id)?;
    let (backup_text, _encoding, base_warnings) =
        decode_for_diff_preview(&snapshot.original_path, &bytes)?;

    let base = DiffSide::new(
        format!("Backup from {}", snapshot.created_at),
        backup_text,
        base_warnings,
    );

    let compare = match content {
        Some(buffer) => DiffSide::new("Unsaved editor buffer", buffer, Vec::new()),
        None => match read_file_for_editor(&snapshot.original_path) {
            Ok(loaded) => DiffSide::new("Saved file on disk", loaded.content, loaded.warnings),
            Err(AppError::NotFound(_)) => DiffSide::new(
                "File missing on disk",
                "",
                vec!["The file no longer exists on disk.".to_string()],
            ),
            Err(err) => return Err(err),
        },
    };

    Ok(DiffPreview::new(snapshot.original_path.clone(), base, compare))
}

/// Reports Hyprland detection, discovered config files (including sourced
/// files), and recognized sections.
///
/// Read-only: nothing is written, reloaded, or applied. The Hyprland module is
/// independent of the NixOS module and does not require NixOS.
#[tauri::command]
pub fn get_hyprland_status(
    state: State<'_, AppState>,
) -> Result<HyprlandStatus, AppError> {
    Ok(state.hyprland.status())
}

/// Lists discovered NixOS/Home Manager configuration roots so the UI can offer
/// a switch target instead of guessing one.
#[tauri::command]
pub fn list_nixos_configs(state: State<'_, AppState>) -> Vec<NixConfigRoot> {
    state.nixos.config_roots()
}

/// Lists NixOS system generations with `nix-env --list-generations`.
///
/// Read-only: nothing is activated, switched, or elevated.
#[tauri::command]
pub fn list_nixos_generations(
    state: State<'_, AppState>,
) -> Result<Vec<GenerationInfo>, AppError> {
    state.nixos.list_generations()
}

/// Previews a switch or rollback and returns the exact command, pending
/// confirmation. Never executes anything.
#[tauri::command]
pub fn prepare_nixos_operation(
    state: State<'_, AppState>,
    operation: SystemOperation,
) -> Result<PendingOperation, AppError> {
    state.nixos.prepare(operation)
}

/// Runs exactly the command shown by a previous `prepare_nixos_operation`.
///
/// Destructive and privileged: the UI calls this only from the explicit
/// confirmation dialog. The operation is consumed, so it cannot run twice. This
/// blocks for the whole `nixos-rebuild switch`, so it runs off the UI thread.
#[tauri::command]
pub async fn confirm_nixos_operation(
    app: tauri::AppHandle,
    pending_id: String,
) -> Result<OperationRun, AppError> {
    let pending_id = pending_id.trim().to_string();
    if pending_id.is_empty() {
        return Err(AppError::InvalidInput(
            "pending operation id must not be empty".to_string(),
        ));
    }

    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>().nixos.confirm(&pending_id)
    })
    .await
    .map_err(|err| AppError::Integration(format!("operation task failed: {err}")))?
}

/// One file to test, as sent by the UI.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConfigFile {
    pub path: String,
    pub content: String,
}

/// Runs the registered validators over in-memory file content and reports the
/// combined result.
///
/// Read-only: nothing is written, applied, reloaded, or switched. A passing
/// report means the static checks found no errors, not that the configuration
/// will work at runtime.
#[tauri::command]
pub async fn test_configuration(
    state: State<'_, AppState>,
    files: Vec<TestConfigFile>,
) -> Result<TestReport, AppError> {
    if files.is_empty() {
        return Err(AppError::InvalidInput(
            "at least one file must be tested".to_string(),
        ));
    }

    let inputs = files
        .into_iter()
        .map(|file| {
            let path = path_from_input(&file.path)?;
            Ok(TestConfigInput::new(path, file.content))
        })
        .collect::<Result<Vec<_>, AppError>>()?;

    test_configurations(state.registry.validators(), &inputs).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_input_keeps_exact_names_including_spaces() {
        // A trailing or leading space is a valid filename character; trimming it
        // would silently point at a different file.
        for raw in [
            "/home/user/notes.txt ",
            " /tmp/leading-space",
            "relative/name.conf",
        ] {
            assert_eq!(
                path_from_input(raw).expect("valid path"),
                PathBuf::from(raw)
            );
        }
    }

    #[test]
    fn path_input_rejects_empty_and_whitespace_only_values() {
        for raw in ["", "   ", "\t\n"] {
            let err = path_from_input(raw).expect_err("blank path must be rejected");
            assert_eq!(err.code(), "INVALID_INPUT", "input {raw:?}");
        }
    }
}
