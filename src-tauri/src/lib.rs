pub mod commands;

use std::sync::Arc;

use app_core::IntegrationRegistry;
use desktop_hyprland::{HyprlandConfigValidator, HyprlandDesktop};
use distro_nixos::{NixConfigValidator, NixosDistro};

/// Shared Tauri application state holding the integration registry.
pub struct AppState {
    pub registry: IntegrationRegistry,
}

/// Builds the default [`IntegrationRegistry`] wired with V1 NixOS + Hyprland integrations.
pub fn build_registry() -> IntegrationRegistry {
    let mut registry = IntegrationRegistry::new();
    registry.register_distro(Arc::new(NixosDistro));
    registry.register_desktop(Arc::new(HyprlandDesktop));
    registry.register_validator(Arc::new(NixConfigValidator));
    registry.register_validator(Arc::new(HyprlandConfigValidator));
    registry
}

/// Initializes and runs the Tauri v2 application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let state = AppState {
        registry: build_registry(),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![commands::get_environment_summary])
        .run(tauri::generate_context!())
        .expect("error while running SysDeck Tauri application");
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
        assert_eq!(registry.validators().len(), 2);
        assert_eq!(registry.validators_for(Path::new("flake.nix")).len(), 1);
        assert_eq!(
            registry.validators_for(Path::new("hyprland.conf")).len(),
            1
        );
    }
}
