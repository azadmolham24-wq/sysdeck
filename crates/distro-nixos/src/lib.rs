use std::path::{Path, PathBuf};

use app_core::{
    AppError, CommandPreview, ConfigRoot, ConfigValidator, DistroAction, DistroCapabilities,
    DistroInfo, DistroIntegration, GenerationInfo, ValidationReport,
};
use async_trait::async_trait;

/// NixOS implementation of [`DistroIntegration`].
#[derive(Debug, Default)]
pub struct NixosDistro;

#[async_trait]
impl DistroIntegration for NixosDistro {
    fn id(&self) -> &'static str {
        "nixos"
    }

    fn display_name(&self) -> &'static str {
        "NixOS"
    }

    fn capabilities(&self) -> DistroCapabilities {
        DistroCapabilities {
            supports_generations: true,
            supports_dry_build: true,
            supports_switch: true,
        }
    }

    async fn detect(&self) -> Result<Option<DistroInfo>, AppError> {
        if Path::new("/etc/NIXOS").exists() {
            Ok(Some(DistroInfo {
                id: self.id().to_string(),
                name: self.display_name().to_string(),
                version: None,
            }))
        } else {
            Ok(None)
        }
    }

    async fn discover_configs(&self) -> Result<Vec<ConfigRoot>, AppError> {
        let mut roots = Vec::new();
        let etc_nixos = PathBuf::from("/etc/nixos");
        if etc_nixos.is_dir() {
            roots.push(ConfigRoot {
                id: "nixos-etc".to_string(),
                label: "System (/etc/nixos)".to_string(),
                path: etc_nixos,
                read_only: true,
            });
        }
        Ok(roots)
    }

    async fn prepare_action(&self, action: DistroAction) -> Result<CommandPreview, AppError> {
        match action {
            DistroAction::DryCheck { target } => Ok(CommandPreview {
                command: "nix".to_string(),
                args: vec!["flake".to_string(), "check".to_string()],
                requires_elevation: false,
                description: format!("Run flake check in {}", target.display()),
                working_dir: Some(target),
            }),
            DistroAction::Build { target } => Ok(CommandPreview {
                command: "nixos-rebuild".to_string(),
                args: vec!["dry-build".to_string()],
                requires_elevation: false,
                description: format!("Dry-build NixOS configuration from {}", target.display()),
                working_dir: Some(target),
            }),
            DistroAction::Switch { target } => Ok(CommandPreview {
                command: "nixos-rebuild".to_string(),
                args: vec!["switch".to_string()],
                requires_elevation: true,
                description: format!("Switch NixOS configuration from {}", target.display()),
                working_dir: Some(target),
            }),
        }
    }

    async fn list_generations(&self) -> Result<Vec<GenerationInfo>, AppError> {
        Ok(Vec::new())
    }
}

/// Configuration validator stub for `.nix` files.
#[derive(Debug, Default)]
pub struct NixConfigValidator;

#[async_trait]
impl ConfigValidator for NixConfigValidator {
    fn id(&self) -> &'static str {
        "nix-syntax"
    }

    fn display_name(&self) -> &'static str {
        "Nix syntax"
    }

    fn supports(&self, path: &Path) -> bool {
        path.extension().and_then(|s| s.to_str()) == Some("nix")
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
    async fn prepares_safe_command_previews() {
        let distro = NixosDistro;
        assert_eq!(distro.id(), "nixos");

        let dry = distro
            .prepare_action(DistroAction::Build {
                target: PathBuf::from("/etc/nixos"),
            })
            .await
            .expect("build preview");
        assert!(!dry.requires_elevation);
        assert_eq!(dry.command, "nixos-rebuild");

        let switch = distro
            .prepare_action(DistroAction::Switch {
                target: PathBuf::from("/etc/nixos"),
            })
            .await
            .expect("switch preview");
        assert!(switch.requires_elevation);
    }

    #[test]
    fn nix_validator_matches_nix_files() {
        let validator = NixConfigValidator;
        assert!(validator.supports(Path::new("flake.nix")));
        assert!(!validator.supports(Path::new("hyprland.conf")));
    }
}
