//! Hyprland desktop integration for SysDeck.
//!
//! This crate is independent of `distro-nixos`: it depends only on `app-core`,
//! so it can be built and tested on a machine with no NixOS configuration at all.
//!
//! Everything here is read-only with respect to the desktop:
//!
//! - **Detection** reports *installed* and *running* separately. `hyprctl`
//!   being runnable means Hyprland is installed; a successful
//!   `hyprctl version` means a compositor is actually running.
//! - **Discovery** finds `$XDG_CONFIG_HOME/hypr` and `/etc/hypr`, selects
//!   `hyprland.conf` or `hyprland.lua`, and follows `source =` /
//!   `require(...)` / `dofile(...)` includes, reporting cycles and missing
//!   files instead of dropping them.
//! - **Sections** recognizes keybindings, monitors, animations, and window
//!   rules in both config formats.
//! - **Validation** is registered with the shared testing framework for both
//!   `.conf` and `.lua` files.
//! - **Runtime state** is queried read-only (`hyprctl -j monitors`,
//!   `hyprctl -j activeworkspace`).
//!
//! It never runs `hyprctl reload`, never writes a config, and never applies a
//! change. [`HyprlandDesktop::prepare_reload`] only returns the command preview
//! for a future confirmed action; this crate cannot execute it.

mod config;
mod detect;
mod host;
mod sections;
mod validate;

#[cfg(test)]
pub(crate) mod fixtures;

use std::path::Path;
use std::sync::Arc;

use app_core::{
    AppError, CommandPreview, ConfigRoot, DesktopCapabilities, DesktopInfo, DesktopIntegration,
    DesktopState,
};
use async_trait::async_trait;
use serde::Serialize;

pub use config::{
    discover_config_roots, find_main_config, load_config_tree, HyprlandConfigFile,
    HyprlandConfigFormat, HyprlandConfigTree, HyprlandMissingSource, CLASSIC_MAIN, LUA_MAIN,
    MAX_SOURCE_DEPTH,
};
pub use detect::{detect_hyprland, HyprlandDetection};
pub use host::{CommandOutput, HyprlandHost, LiveHyprlandHost};
pub use sections::{summarize, HyprlandEntry, HyprlandSection, HyprlandSummary};
pub use validate::HyprlandConfigValidator;

/// Everything the Hyprland panel shows, gathered read-only in one call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandStatus {
    pub detection: HyprlandDetection,
    pub config: HyprlandConfigTree,
    pub summary: HyprlandSummary,
}

/// Hyprland implementation of [`DesktopIntegration`].
pub struct HyprlandDesktop {
    host: Arc<dyn HyprlandHost>,
}

impl HyprlandDesktop {
    /// Uses the real filesystem, environment, and process table.
    pub fn new() -> Self {
        Self {
            host: Arc::new(LiveHyprlandHost),
        }
    }

    /// Uses an injected host (fixtures in tests).
    pub fn with_host(host: Arc<dyn HyprlandHost>) -> Self {
        Self { host }
    }

    pub fn host(&self) -> &Arc<dyn HyprlandHost> {
        &self.host
    }

    /// Detects Hyprland and inspects the discovered config, never applying it.
    pub fn status(&self) -> HyprlandStatus {
        let config = load_config_tree(self.host.as_ref(), None);
        let summary = summarize(self.host.as_ref(), &config);

        HyprlandStatus {
            detection: detect_hyprland(self.host.as_ref()),
            config,
            summary,
        }
    }

    /// Loads the config tree for one specific file, or discovery when `None`.
    pub fn config_tree(&self, main: Option<&Path>) -> HyprlandConfigTree {
        load_config_tree(self.host.as_ref(), main)
    }
}

impl Default for HyprlandDesktop {
    fn default() -> Self {
        Self::new()
    }
}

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

    /// Returns `Some` when Hyprland is installed or running; the richer
    /// installed/running split is available from [`HyprlandDesktop::status`].
    async fn detect(&self) -> Result<Option<DesktopInfo>, AppError> {
        let detection = detect_hyprland(self.host.as_ref());

        if !detection.installed && !detection.running {
            return Ok(None);
        }

        Ok(Some(DesktopInfo {
            id: self.id().to_string(),
            name: self.display_name().to_string(),
            session_type: detection
                .session_type
                .clone()
                .or_else(|| detection.session_desktop.clone()),
        }))
    }

    async fn discover_configs(&self) -> Result<Vec<ConfigRoot>, AppError> {
        Ok(discover_config_roots(self.host.as_ref()))
    }

    /// Queries `hyprctl` read-only. Returns an empty snapshot when Hyprland is
    /// not running, and reports unparseable output instead of hiding it.
    async fn query_state(&self) -> Result<DesktopState, AppError> {
        let host = self.host.as_ref();

        let monitors = match host.run("hyprctl", &["-j".to_string(), "monitors".to_string()]) {
            Ok(output) if output.success() => parse_monitors(&output)?,
            Ok(_) => return Ok(DesktopState::default()),
            Err(err) => return Err(err),
        };

        let active_workspace = match host.run(
            "hyprctl",
            &["-j".to_string(), "activeworkspace".to_string()],
        ) {
            Ok(output) if output.success() => parse_active_workspace(&output),
            Ok(_) => None,
            Err(_) => None,
        };

        Ok(DesktopState {
            monitors,
            active_workspace,
        })
    }

    /// Returns the exact command a future reload would run. Nothing is executed.
    async fn prepare_reload(&self) -> Result<CommandPreview, AppError> {
        Ok(CommandPreview {
            command: "hyprctl".to_string(),
            args: vec!["reload".to_string()],
            requires_elevation: false,
            description:
                "Reload the running Hyprland configuration. This re-reads the config and applies it to the live session; existing windows stay open."
                    .to_string(),
            working_dir: None,
        })
    }
}

fn parse_monitors(output: &CommandOutput) -> Result<Vec<String>, AppError> {
    let value: serde_json::Value = serde_json::from_str(&output.stdout).map_err(|err| {
        AppError::Integration(format!(
            "could not parse `hyprctl -j monitors` output ({err}). Raw output:\n{}",
            output.stdout
        ))
    })?;

    Ok(value
        .as_array()
        .map(|monitors| {
            monitors
                .iter()
                .filter_map(|monitor| {
                    monitor
                        .get("name")
                        .and_then(|name| name.as_str())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default())
}

fn parse_active_workspace(output: &CommandOutput) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(&output.stdout).ok()?;
    value
        .get("name")
        .and_then(|name| name.as_str())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHyprlandHost;

    const VERSION_OUTPUT: &str =
        "Hyprland 0.57.2 built from branch v0.57.2-b\nTag: v0.57.2, commits: -1\n";

    fn running_host() -> FixtureHyprlandHost {
        FixtureHyprlandHost::new("/home/fixture")
            .env("HYPRLAND_INSTANCE_SIGNATURE", "abc_1_2")
            .env("XDG_CURRENT_DESKTOP", "Hyprland")
            .env("XDG_SESSION_TYPE", "wayland")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "source = binds.conf\nmonitor = eDP-1, preferred, auto, 1\n",
            )
            .file(
                "/home/fixture/.config/hypr/binds.conf",
                "bind = SUPER, Q, exec, kitty\n",
            )
            .command("hyprctl", VERSION_OUTPUT, "", 0)
    }

    #[tokio::test]
    async fn detects_a_running_session() {
        let desktop = HyprlandDesktop::with_host(Arc::new(running_host()));

        let info = desktop
            .detect()
            .await
            .expect("detection")
            .expect("Hyprland should be detected");

        assert_eq!(info.id, "hyprland");
        assert_eq!(info.name, "Hyprland");
        assert_eq!(info.session_type.as_deref(), Some("wayland"));
    }

    #[tokio::test]
    async fn detects_an_installed_but_stopped_session() {
        let host = FixtureHyprlandHost::new("/home/fixture").command(
            "hyprctl",
            "",
            "Couldn't connect to the Hyprland compositor\n",
            1,
        );
        let desktop = HyprlandDesktop::with_host(Arc::new(host));

        let info = desktop.detect().await.expect("detection");
        assert!(info.is_some(), "an installed Hyprland is still detected");
    }

    #[tokio::test]
    async fn does_not_detect_a_host_without_hyprland() {
        let host = FixtureHyprlandHost::new("/home/fixture");
        let desktop = HyprlandDesktop::with_host(Arc::new(host));

        assert!(desktop.detect().await.expect("detection").is_none());
    }

    #[tokio::test]
    async fn discovers_user_config_roots() {
        let desktop = HyprlandDesktop::with_host(Arc::new(running_host()));

        let roots = desktop.discover_configs().await.expect("discovery");

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].id, "hyprland-user");
        assert_eq!(
            roots[0].path,
            std::path::PathBuf::from("/home/fixture/.config/hypr")
        );
    }

    #[test]
    fn status_includes_detection_tree_and_summary() {
        let desktop = HyprlandDesktop::with_host(Arc::new(running_host()));

        let status = desktop.status();

        assert!(status.detection.running);
        assert_eq!(status.detection.version.as_deref(), Some("0.57.2"));
        assert_eq!(status.config.files.len(), 2);
        assert_eq!(status.summary.keybindings.len(), 1);
        assert_eq!(status.summary.monitors.len(), 1);
        assert_eq!(status.summary.scanned_files, 2);
    }

    #[tokio::test]
    async fn preparing_a_reload_never_runs_it() {
        let host = Arc::new(running_host());
        let desktop = HyprlandDesktop::with_host(host.clone());

        let preview = desktop.prepare_reload().await.expect("reload preview");

        assert_eq!(preview.command, "hyprctl");
        assert_eq!(preview.args, vec!["reload"]);
        assert!(!preview.requires_elevation);
        assert!(preview.description.contains("Reload"));
        assert!(
            host.runs().is_empty(),
            "a reload preview must never execute anything"
        );
    }

    #[tokio::test]
    async fn queries_monitors_and_the_active_workspace_read_only() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .env("HYPRLAND_INSTANCE_SIGNATURE", "abc_1_2")
            .command(
                "hyprctl",
                "[{\"name\":\"eDP-1\",\"focused\":true},{\"name\":\"HDMI-A-1\"}]",
                "",
                0,
            );
        let desktop = HyprlandDesktop::with_host(Arc::new(host));

        // `hyprctl` is one fixture program; the active-workspace query reuses
        // the monitors payload, which has no `name` at the top level.
        let state = desktop.query_state().await.expect("runtime state");

        assert_eq!(state.monitors, vec!["eDP-1", "HDMI-A-1"]);
        assert_eq!(state.active_workspace, None);
    }

    #[tokio::test]
    async fn reports_unparseable_monitor_output_instead_of_hiding_it() {
        let host = FixtureHyprlandHost::new("/home/fixture").command("hyprctl", "not json", "", 0);
        let desktop = HyprlandDesktop::with_host(Arc::new(host));

        let err = desktop
            .query_state()
            .await
            .expect_err("bad JSON should be reported");

        assert!(err.to_string().contains("could not parse"));
        assert!(err.to_string().contains("not json"));
    }

    #[tokio::test]
    async fn an_empty_state_is_returned_when_hyprland_is_not_running() {
        let host = FixtureHyprlandHost::new("/home/fixture").command(
            "hyprctl",
            "",
            "Couldn't connect to the Hyprland compositor\n",
            1,
        );
        let desktop = HyprlandDesktop::with_host(Arc::new(host));

        let state = desktop.query_state().await.expect("state");

        assert!(state.monitors.is_empty());
        assert!(state.active_workspace.is_none());
    }

    #[test]
    fn declares_its_identity_and_capabilities() {
        let desktop = HyprlandDesktop::new();

        assert_eq!(desktop.id(), "hyprland");
        assert_eq!(desktop.display_name(), "Hyprland");

        let caps = desktop.capabilities();
        assert!(caps.supports_live_state);
        assert!(caps.supports_reload);
    }

    #[test]
    fn parses_active_workspace_names() {
        let output = CommandOutput {
            program: "hyprctl".to_string(),
            args: vec!["-j".to_string(), "activeworkspace".to_string()],
            status_code: Some(0),
            stdout: "{\"id\":3,\"name\":\"3\"}".to_string(),
            stderr: String::new(),
        };

        assert_eq!(parse_active_workspace(&output).as_deref(), Some("3"));
    }
}
