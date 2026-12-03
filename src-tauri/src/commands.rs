use app_core::{AppError, DesktopInfo, DistroInfo};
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
