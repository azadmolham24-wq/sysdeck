use app_core::{AppError, AppPaths, AppSettings, DesktopInfo, DistroInfo, SettingsLoadResult};
use serde::Serialize;
use tauri::State;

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
