pub mod commands;
pub mod terminal;

use std::sync::Arc;

use app_core::{AppPaths, BasicTextValidator, IntegrationRegistry};
use tauri::Manager;
use desktop_hyprland::{HyprlandConfigValidator, HyprlandDesktop};
use distro_nixos::{
    LiveNixosHost, NixConfigValidator, NixFlakeCheckValidator, NixosDistro, NixosOperations,
};

/// Shared Tauri application state holding the integration registry and XDG paths.
pub struct AppState {
    pub registry: IntegrationRegistry,
    pub paths: AppPaths,
    /// Generations and confirmed switch/rollback operations.
    pub nixos: NixosOperations,
    /// Read-only Hyprland detection, config discovery, and section summary.
    pub hyprland: HyprlandDesktop,
}

/// Builds the default [`IntegrationRegistry`] wired with V1 NixOS + Hyprland integrations.
pub fn build_registry() -> IntegrationRegistry {
    let mut registry = IntegrationRegistry::new();
    registry.register_distro(Arc::new(NixosDistro::new()));
    registry.register_desktop(Arc::new(HyprlandDesktop::new()));
    registry.register_validator(Arc::new(NixConfigValidator::new()));
    registry.register_validator(Arc::new(NixFlakeCheckValidator::new()));
    registry.register_validator(Arc::new(HyprlandConfigValidator));
    registry.register_validator(Arc::new(BasicTextValidator));
    registry
}

/// Initializes and runs the Tauri v2 application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = AppPaths::from_env().expect("failed to resolve XDG directories");
    let state = AppState {
        registry: build_registry(),
        paths,
        nixos: NixosOperations::new(Arc::new(LiveNixosHost)),
        hyprland: HyprlandDesktop::new(),
    };

    let app = tauri::Builder::default()
        .manage(state)
        .manage(terminal::TerminalManager::new())
        .invoke_handler(tauri::generate_handler![
            commands::get_environment_summary,
            commands::get_app_paths,
            commands::load_settings,
            commands::save_settings,
            commands::get_initial_browse_dir,
            commands::list_directory,
            commands::read_file_content,
            commands::save_file_content,
            commands::list_backups,
            commands::restore_backup,
            commands::diff_editor_buffer,
            commands::diff_with_backup,
            commands::test_configuration,
            commands::get_hyprland_status,
            commands::list_nixos_configs,
            commands::list_nixos_generations,
            commands::prepare_nixos_operation,
            commands::confirm_nixos_operation,
            commands::create_terminal_session,
            commands::write_terminal,
            commands::resize_terminal,
            commands::close_terminal,
        ])
        .build(tauri::generate_context!())
        .expect("error while building SysDeck Tauri application");

    app.run(|app_handle, event| {
        // Never leave shell processes behind when the window closes.
        if let tauri::RunEvent::Exit = event {
            if let Some(manager) = app_handle.try_state::<terminal::TerminalManager>() {
                manager.kill_all();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn registry_wires_v1_integrations_and_validators() {
        let registry = build_registry();
        assert_eq!(registry.distros().len(), 1);
        assert_eq!(registry.desktops().len(), 1);
        assert_eq!(registry.validators().len(), 4);
        assert_eq!(registry.validators_for(Path::new("flake.nix")).len(), 3);
        assert_eq!(
            registry.validators_for(Path::new("hyprland.conf")).len(),
            2
        );
        assert_eq!(
            registry.validators_for(Path::new("hyprland.lua")).len(),
            1,
            "only the Hyprland validator understands Lua configs"
        );
    }
}
