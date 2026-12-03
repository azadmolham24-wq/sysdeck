//! Non-activating NixOS build/check command previews.
//!
//! - `dry-build` shows what NixOS would build.
//! - `build` builds the configuration into `./result` without activating it,
//!   adding it to the bootloader, or switching generations.
//!
//! `switch` is previewed for completeness but is never executed by the first
//! half of the integration; activation is deliberately left to a later phase.

use std::path::{Path, PathBuf};

use app_core::{AppError, CommandPreview, DistroAction};

use crate::discover::{root_for_path, NixConfigLayout, NixConfigRoot};
use crate::host::NixosHost;

/// The Home Manager root is discoverable and validatable, but `nixos-rebuild`
/// must not be pointed at it.
const HOME_MANAGER_ID: &str = "home-manager";

/// Location of the traditional NixOS entry point inside a root.
fn traditional_config(root: &NixConfigRoot) -> PathBuf {
    root.entry_points
        .iter()
        .find(|entry| entry.file_name == "configuration.nix")
        .map(|entry| entry.path.clone())
        .unwrap_or_else(|| root.root.path.join("configuration.nix"))
}

/// Builds the `nixos-rebuild` selector for a discovered root.
///
/// Flake and mixed roots use `--flake <dir>`; traditional roots use
/// `-f <dir>/configuration.nix`.
fn selector(host: &dyn NixosHost, target: &Path) -> Result<(Vec<String>, PathBuf), AppError> {
    let root = root_for_path(host, target).ok_or_else(|| {
        AppError::InvalidInput(format!(
            "{} is not a discovered NixOS configuration root",
            target.display()
        ))
    })?;

    if root.root.id == HOME_MANAGER_ID {
        return Err(AppError::Unsupported(
            "Home Manager configurations are validated but not built by the NixOS integration"
                .to_string(),
        ));
    }

    let args = match root.layout {
        NixConfigLayout::Flake | NixConfigLayout::Mixed => vec![
            "--flake".to_string(),
            root.root.path.display().to_string(),
        ],
        NixConfigLayout::Traditional => vec![
            "-f".to_string(),
            traditional_config(&root).display().to_string(),
        ],
    };

    Ok((args, root.root.path.clone()))
}

/// Produces the two-phase preview for a NixOS action.
pub fn preview_for(
    host: &dyn NixosHost,
    action: DistroAction,
) -> Result<CommandPreview, AppError> {
    let (target, subcommand, requires_elevation, description) = match action {
        DistroAction::DryCheck { target } => (
            target.clone(),
            "dry-build",
            false,
            format!(
                "Show what NixOS would build from {} without activating it",
                target.display()
            ),
        ),
        DistroAction::Build { target } => (
            target.clone(),
            "build",
            false,
            format!(
                "Build the NixOS configuration from {} without activating or switching",
                target.display()
            ),
        ),
        DistroAction::Switch { target } => (
            target.clone(),
            "switch",
            true,
            format!(
                "Switch the NixOS configuration from {} (activates it and changes the default boot generation)",
                target.display()
            ),
        ),
    };

    let (selector_args, working_dir) = selector(host, &target)?;
    let mut args = vec![subcommand.to_string()];
    args.extend(selector_args);

    Ok(CommandPreview {
        command: "nixos-rebuild".to_string(),
        args,
        requires_elevation,
        description,
        working_dir: Some(working_dir),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHost;

    fn flake_host() -> FixtureHost {
        FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/flake.nix", "")
    }

    fn traditional_host() -> FixtureHost {
        FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/configuration.nix", "")
    }

    #[test]
    fn previews_a_flake_build_without_activation() {
        let host = flake_host();
        let preview = preview_for(
            &host,
            DistroAction::Build {
                target: PathBuf::from("/etc/nixos"),
            },
        )
        .expect("build preview");

        assert_eq!(preview.command, "nixos-rebuild");
        assert_eq!(
            preview.args,
            vec!["build", "--flake", "/etc/nixos"]
        );
        assert!(!preview.requires_elevation);
        assert!(!preview.args.iter().any(|arg| arg == "switch"));
        assert_eq!(preview.working_dir, Some(PathBuf::from("/etc/nixos")));
        assert!(preview.description.contains("without activating"));
    }

    #[test]
    fn previews_a_traditional_build_without_activation() {
        let host = traditional_host();
        let preview = preview_for(
            &host,
            DistroAction::Build {
                target: PathBuf::from("/etc/nixos"),
            },
        )
        .expect("build preview");

        assert_eq!(
            preview.args,
            vec!["build", "-f", "/etc/nixos/configuration.nix"]
        );
        assert!(!preview.requires_elevation);
        assert!(!preview.args.iter().any(|arg| arg == "switch"));
    }

    #[test]
    fn previews_a_dry_build_for_both_layouts() {
        let flake = preview_for(
            &flake_host(),
            DistroAction::DryCheck {
                target: PathBuf::from("/etc/nixos"),
            },
        )
        .expect("dry-build preview");
        assert_eq!(flake.args, vec!["dry-build", "--flake", "/etc/nixos"]);

        let traditional = preview_for(
            &traditional_host(),
            DistroAction::DryCheck {
                target: PathBuf::from("/etc/nixos"),
            },
        )
        .expect("dry-build preview");
        assert_eq!(
            traditional.args,
            vec!["dry-build", "-f", "/etc/nixos/configuration.nix"]
        );
    }

    #[test]
    fn previews_a_switch_only_with_explicit_elevation() {
        let preview = preview_for(
            &flake_host(),
            DistroAction::Switch {
                target: PathBuf::from("/etc/nixos"),
            },
        )
        .expect("switch preview");

        assert_eq!(preview.args, vec!["switch", "--flake", "/etc/nixos"]);
        assert!(preview.requires_elevation);
    }

    #[test]
    fn rejects_unknown_roots_and_home_manager_builds() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/home/fixture/.config/home-manager")
            .file("/home/fixture/.config/home-manager/home.nix", "");

        let err = preview_for(
            &host,
            DistroAction::Build {
                target: PathBuf::from("/home/fixture/.config/home-manager"),
            },
        )
        .expect_err("Home Manager is not built by nixos-rebuild");
        assert!(err.to_string().contains("Home Manager"));

        let err = preview_for(
            &host,
            DistroAction::Build {
                target: PathBuf::from("/tmp/unknown"),
            },
        )
        .expect_err("unknown roots are rejected");
        assert!(err.to_string().contains("not a discovered"));
    }
}
