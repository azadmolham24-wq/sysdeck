//! NixOS distribution integration for SysDeck.
//!
//! The first half of the integration is read-only:
//!
//! - **Detection** accepts `/etc/NIXOS` or a working `nixos-version`; a plain
//!   Nix installation is not treated as NixOS.
//! - **Discovery** reports `/etc/nixos`, Home Manager, and user-owned roots,
//!   recognizing traditional (`configuration.nix`/`home.nix`) and flake layouts
//!   (including mixed roots) instead of assuming one layout.
//! - **Validation** registers `nix-instantiate --parse` and
//!   `nix flake check --no-build` with the shared testing framework.
//! - **Builds** run `nixos-rebuild build`/`dry-build`, which never activate,
//!   never change the boot default, and never switch generations.
//! - **Generation listing** runs `nixos-rebuild list-generations --json`
//!   (read-only, works unprivileged).
//! - **Switch/rollback** are prepared with their exact `sudo -n` command and
//!   run only after explicit confirmation through
//!   [`NixosOperations::confirm`]; nothing here is automatic or silent.

mod actions;
mod discover;
mod host;
mod operations;
mod validate;

#[cfg(test)]
pub(crate) mod fixtures;

use std::path::Path;
use std::sync::Arc;

use app_core::{
    AppError, CommandPreview, ConfigRoot, DistroAction, DistroCapabilities, DistroInfo,
    DistroIntegration, GenerationInfo,
};
use async_trait::async_trait;

pub use actions::preview_for;
pub use discover::{
    discover_config_roots, root_for_path, NixConfigEntry, NixConfigLayout, NixConfigRoot,
};
pub use host::{CommandOutput, LiveNixosHost, NixosHost};
pub use operations::{
    list_generations, parse_generations, HostExecutor, NixosOperations, OperationRun,
    PendingOperation, SystemExecutor, SystemOperation, SYSTEM_PROFILE,
};
pub use validate::{NixConfigValidator, NixFlakeCheckValidator};

/// Full output of a non-activating NixOS build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRun {
    /// The command that was run, before it ran.
    pub preview: CommandPreview,
    /// Complete stdout, stderr, and exit status, unfiltered.
    pub output: CommandOutput,
}

/// NixOS implementation of [`DistroIntegration`].
pub struct NixosDistro {
    host: Arc<dyn NixosHost>,
}

impl NixosDistro {
    /// Uses the real filesystem and process table.
    pub fn new() -> Self {
        Self {
            host: Arc::new(LiveNixosHost),
        }
    }

    /// Uses an injected host (fixtures in tests, other shells later).
    pub fn with_host(host: Arc<dyn NixosHost>) -> Self {
        Self { host }
    }

    pub fn host(&self) -> &Arc<dyn NixosHost> {
        &self.host
    }

    /// Discovers configuration roots with their layout and entry points.
    pub async fn discover_layouts(&self) -> Result<Vec<NixConfigRoot>, AppError> {
        Ok(discover_config_roots(self.host.as_ref()))
    }

    /// Builds the configuration without activating it and returns the complete
    /// command output. Never switches generations.
    pub async fn build(&self, target: &Path) -> Result<BuildRun, AppError> {
        let preview = self
            .prepare_action(DistroAction::Build {
                target: target.to_path_buf(),
            })
            .await?;

        let output = self
            .host
            .run(&preview.command, &preview.args, preview.working_dir.as_deref())?;

        Ok(BuildRun { preview, output })
    }
}

impl Default for NixosDistro {
    fn default() -> Self {
        Self::new()
    }
}

fn first_non_empty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

async fn detect(host: &dyn NixosHost) -> Result<Option<DistroInfo>, AppError> {
    let marker = host.exists(Path::new("/etc/NIXOS"));
    let version = host
        .run("nixos-version", &[], None)
        .ok()
        .filter(CommandOutput::success)
        .and_then(|output| first_non_empty_line(&output.stdout));

    if marker || version.is_some() {
        Ok(Some(DistroInfo {
            id: "nixos".to_string(),
            name: "NixOS".to_string(),
            version,
        }))
    } else {
        Ok(None)
    }
}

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
        detect(self.host.as_ref()).await
    }

    async fn discover_configs(&self) -> Result<Vec<ConfigRoot>, AppError> {
        Ok(self
            .discover_layouts()
            .await?
            .into_iter()
            .map(|root| root.root)
            .collect())
    }

    async fn prepare_action(
        &self,
        action: DistroAction,
    ) -> Result<CommandPreview, AppError> {
        self::preview_for(self.host.as_ref(), action)
    }

    /// Lists system generations read-only; never switches or elevates.
    async fn list_generations(&self) -> Result<Vec<GenerationInfo>, AppError> {
        operations::list_generations(self.host.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHost;

    fn nixos_host() -> FixtureHost {
        FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/flake.nix", "")
            .file("/etc/nixos/configuration.nix", "")
            .file("/etc/NIXOS", "")
            .command("nixos-version", "24.11.20241130.abc (Vicuna)\n", "", 0)
    }

    #[tokio::test]
    async fn detects_nixos_from_the_marker_and_reports_its_version() {
        let host = nixos_host();
        let distro = NixosDistro::with_host(Arc::new(host));

        let info = distro
            .detect()
            .await
            .expect("detection")
            .expect("NixOS should be detected");

        assert_eq!(info.id, "nixos");
        assert_eq!(info.name, "NixOS");
        assert_eq!(info.version.as_deref(), Some("24.11.20241130.abc (Vicuna)"));
    }

    #[tokio::test]
    async fn detects_nixos_from_nixos_version_without_the_marker() {
        let host = FixtureHost::new("/home/fixture")
            .command("nixos-version", "25.05pre\n", "", 0);

        let info = NixosDistro::with_host(Arc::new(host))
            .detect()
            .await
            .expect("detection")
            .expect("NixOS should be detected");

        assert_eq!(info.version.as_deref(), Some("25.05pre"));
    }

    #[tokio::test]
    async fn does_not_detect_a_plain_nix_install_as_nixos() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/home/fixture/.config/nix")
            .file("/home/fixture/.config/nix/flake.nix", "")
            .command("nix", "nix (Nix) 2.25.1\n", "", 0);

        let detected = NixosDistro::with_host(Arc::new(host))
            .detect()
            .await
            .expect("detection");

        assert!(detected.is_none());
    }

    #[tokio::test]
    async fn discovers_system_and_user_roots_in_both_layouts() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/flake.nix", "")
            .dir("/home/fixture/.config/home-manager")
            .file("/home/fixture/.config/home-manager/home.nix", "");
        let distro = NixosDistro::with_host(Arc::new(host));

        let roots = distro.discover_layouts().await.expect("discovery");
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].layout, NixConfigLayout::Flake);
        assert_eq!(roots[1].layout, NixConfigLayout::Traditional);

        let trait_roots = distro.discover_configs().await.expect("trait discovery");
        assert_eq!(trait_roots.len(), 2);
        assert!(trait_roots[0].read_only);
        assert!(!trait_roots[1].read_only);
    }

    #[tokio::test]
    async fn build_returns_the_complete_command_output() {
        let stdout = "building the system configuration...\n";
        let stderr = "warning: the group 'nixbld' does not exist\n";
        let host = nixos_host()
            .command("nixos-rebuild", stdout, stderr, 0);
        let host = Arc::new(host);
        let distro = NixosDistro::with_host(host.clone());

        let run = distro
            .build(Path::new("/etc/nixos"))
            .await
            .expect("build run");

        assert_eq!(run.preview.command, "nixos-rebuild");
        assert_eq!(run.preview.args, vec!["build", "--flake", "/etc/nixos"]);
        assert!(!run.preview.requires_elevation);
        assert_eq!(run.output.stdout, stdout);
        assert_eq!(run.output.stderr, stderr);
        assert_eq!(run.output.status_code, Some(0));

        let recorded = host.runs();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].program, "nixos-rebuild");
    }

    #[tokio::test]
    async fn build_reports_failures_without_switching() {
        let stderr = "error: flake 'path:/etc/nixos' does not provide attribute 'nixosConfigurations.fixture'";
        let host = nixos_host().command("nixos-rebuild", "", stderr, 1);
        let distro = NixosDistro::with_host(Arc::new(host));

        let run = distro
            .build(Path::new("/etc/nixos"))
            .await
            .expect("build run");

        assert_eq!(run.output.status_code, Some(1));
        assert_eq!(run.output.stderr, stderr);
        assert!(!run
            .preview
            .args
            .iter()
            .any(|arg| arg == "switch" || arg == "boot"));
    }

    #[tokio::test]
    async fn preparing_a_switch_never_runs_a_command() {
        let host = Arc::new(nixos_host());
        let distro = NixosDistro::with_host(host.clone());

        let preview = distro
            .prepare_action(DistroAction::Switch {
                target: std::path::PathBuf::from("/etc/nixos"),
            })
            .await
            .expect("switch preview");

        assert_eq!(preview.command, "sudo");
        assert!(preview.requires_elevation);
        assert!(
            host.runs().is_empty(),
            "a preview must never execute the operation"
        );
    }

    #[tokio::test]
    async fn discovery_is_empty_on_a_non_nixos_host() {
        let host = FixtureHost::new("/home/fixture");
        let distro = NixosDistro::with_host(Arc::new(host));

        assert!(distro.discover_layouts().await.expect("discovery").is_empty());
        assert!(distro
            .list_generations()
            .await
            .expect("generations")
            .is_empty());
    }

    #[test]
    fn declares_its_capabilities() {
        let distro = NixosDistro::new();
        assert_eq!(distro.id(), "nixos");
        assert_eq!(distro.display_name(), "NixOS");

        let caps = distro.capabilities();
        assert!(caps.supports_dry_build);
        assert!(caps.supports_generations);
        assert!(caps.supports_switch);
    }
}
