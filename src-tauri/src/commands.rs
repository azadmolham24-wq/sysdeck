use std::path::{Path, PathBuf};

use app_core::{
    list_directory as core_list_directory, read_file_for_editor, save_file as core_save_file,
    AppError, AppPaths, AppSettings, BackupSnapshot, BackupStore, DesktopInfo, DirectoryListing,
    DistroInfo, FileContent, LineEnding, RestoreResult, SaveFileResult, SettingsLoadResult,
    TextEncoding,
};
use serde::Serialize;
use tauri::State;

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
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }
    core_list_directory(Path::new(trimmed), limit)
}

/// Reads a UTF-8 file read-only for display in the editor workspace.
#[tauri::command]
pub fn read_file_content(path: String) -> Result<FileContent, AppError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }
    read_file_for_editor(Path::new(trimmed))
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
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("path must not be empty".to_string()));
    }
    let store = BackupStore::new(&state.paths.backups_dir);
    core_save_file(
        Path::new(trimmed),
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
