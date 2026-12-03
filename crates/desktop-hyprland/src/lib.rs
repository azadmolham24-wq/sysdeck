use std::path::{Path, PathBuf};

use app_core::{
    AppError, CommandPreview, ConfigRoot, ConfigValidator, DesktopCapabilities, DesktopInfo,
    DesktopIntegration, DesktopState, ValidationReport,
};
use async_trait::async_trait;

/// Hyprland implementation of [`DesktopIntegration`].
#[derive(Debug, Default)]
pub struct HyprlandDesktop;

#[async_trait]
impl DesktopIntegration for HyprlandDesktop {
    fn id(&self) -> &'static str {
        "hyprland"
    }

    fn display_name(&self) -> &'static str {
        "Hyprland"
    }

    fn capabilities(&self) -> DesktopCapabilities {
        DesktopCapabilities {
            supports_live_state: true,
            supports_reload: true,
        }
    }

    async fn detect(&self) -> Result<Option<DesktopInfo>, AppError> {
        let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE");
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
        if sig.is_some() || desktop.as_deref() == Some("Hyprland") {
            Ok(Some(DesktopInfo {
                id: self.id().to_string(),
                name: self.display_name().to_string(),
                session_type: std::env::var("XDG_SESSION_TYPE").ok(),
            }))
        } else {
            Ok(None)
        }
    }

    async fn discover_configs(&self) -> Result<Vec<ConfigRoot>, AppError> {
        let mut roots = Vec::new();
        if let Some(home) = std::env::var_os("HOME") {
            let hypr_dir = PathBuf::from(home).join(".config/hypr");
            if hypr_dir.is_dir() {
                roots.push(ConfigRoot {
                    id: "hyprland-user".to_string(),
                    label: "Hyprland (~/.config/hypr)".to_string(),
                    path: hypr_dir,
                    read_only: false,
                });
            }
        }
        Ok(roots)
    }

    async fn query_state(&self) -> Result<DesktopState, AppError> {
        Ok(DesktopState::default())
    }

    async fn prepare_reload(&self) -> Result<CommandPreview, AppError> {
        Ok(CommandPreview {
            command: "hyprctl".to_string(),
            args: vec!["reload".to_string()],
            requires_elevation: false,
            description: "Reload Hyprland configuration".to_string(),
            working_dir: None,
        })
    }
}

/// Configuration validator stub for Hyprland `.conf` files.
#[derive(Debug, Default)]
pub struct HyprlandConfigValidator;

#[async_trait]
impl ConfigValidator for HyprlandConfigValidator {
    fn id(&self) -> &'static str {
        "hyprland-conf"
    }

    fn display_name(&self) -> &'static str {
        "Hyprland config"
    }

    fn supports(&self, path: &Path) -> bool {
        let is_hypr_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.starts_with("hypr") && name.ends_with(".conf"));
        let in_hypr_dir = path
            .components()
            .any(|c| c.as_os_str().to_string_lossy() == "hypr");
        is_hypr_name || (in_hypr_dir && path.extension().and_then(|s| s.to_str()) == Some("conf"))
    }

    async fn validate(&self, _path: &Path, _content: &str) -> Result<ValidationReport, AppError> {
        Ok(ValidationReport {
            validator_id: self.id().to_string(),
            valid: true,
            diagnostics: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prepares_non_elevated_reload_preview() {
        let hypr = HyprlandDesktop;
        assert_eq!(hypr.id(), "hyprland");
        let preview = hypr.prepare_reload().await.expect("reload preview");
        assert_eq!(preview.command, "hyprctl");
        assert_eq!(preview.args, vec!["reload"]);
        assert!(!preview.requires_elevation);
    }

    #[test]
    fn hyprland_validator_matches_hypr_configs() {
        let validator = HyprlandConfigValidator;
        assert!(validator.supports(Path::new("/home/user/.config/hypr/hyprland.conf")));
        assert!(validator.supports(Path::new("/home/user/.config/hypr/monitors.conf")));
        assert!(!validator.supports(Path::new("flake.nix")));
    }
}
