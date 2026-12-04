//! NixOS configuration discovery across traditional and flake layouts.
//!
//! Real NixOS setups are not uniform: `/etc/nixos` may be a traditional
//! `configuration.nix`, a flake, or both; users may keep flakes under
//! `$XDG_CONFIG_HOME` or `$HOME`; Home Manager has its own `home.nix`/flake.
//! Discovery reports every existing root with its layout instead of assuming
//! one canonical location.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use app_core::ConfigRoot;
use serde::Serialize;

use crate::host::NixosHost;

/// Recognized layout of a NixOS/Home Manager configuration root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NixConfigLayout {
    /// Only a traditional entry point (e.g. `configuration.nix`, `home.nix`).
    Traditional,
    /// Only a `flake.nix`.
    Flake,
    /// Both a flake and a traditional entry point live in the same directory.
    Mixed,
}

/// A recognized entry point inside a configuration root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NixConfigEntry {
    /// File name relative to the root (`flake.nix`, `configuration.nix`, `home.nix`).
    pub file_name: String,
    pub path: PathBuf,
}

/// A discovered configuration root with its layout and entry points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NixConfigRoot {
    pub root: ConfigRoot,
    pub layout: NixConfigLayout,
    pub entry_points: Vec<NixConfigEntry>,
}

/// Known root directories, in display order.
struct Candidate {
    id: &'static str,
    label: &'static str,
    path: PathBuf,
    read_only: bool,
    /// Traditional entry point name for this root (`configuration.nix` or `home.nix`).
    traditional_entry: &'static str,
}

fn candidates(host: &dyn NixosHost) -> Vec<Candidate> {
    let mut candidates = vec![Candidate {
        id: "nixos-etc",
        label: "System (/etc/nixos)",
        path: PathBuf::from("/etc/nixos"),
        read_only: true,
        traditional_entry: "configuration.nix",
    }];

    if let Some(config_home) = host.config_home() {
        candidates.push(Candidate {
            id: "home-manager",
            label: "Home Manager (~/.config/home-manager)",
            path: config_home.join("home-manager"),
            read_only: false,
            traditional_entry: "home.nix",
        });
        candidates.push(Candidate {
            id: "nixos-user-flake",
            label: "NixOS user configuration (~/.config/nixos)",
            path: config_home.join("nixos"),
            read_only: false,
            traditional_entry: "configuration.nix",
        });
        candidates.push(Candidate {
            id: "nix-user-flake",
            label: "Nix user configuration (~/.config/nix)",
            path: config_home.join("nix"),
            read_only: false,
            traditional_entry: "configuration.nix",
        });
    }

    if let Some(home) = host.home_dir() {
        candidates.push(Candidate {
            id: "nixos-home",
            label: "NixOS configuration (~/nixos)",
            path: home.join("nixos"),
            read_only: false,
            traditional_entry: "configuration.nix",
        });
        candidates.push(Candidate {
            id: "nixos-config-home",
            label: "NixOS configuration (~/nixos-config)",
            path: home.join("nixos-config"),
            read_only: false,
            traditional_entry: "configuration.nix",
        });
    }

    candidates
}

fn inspect(host: &dyn NixosHost, candidate: Candidate) -> Option<NixConfigRoot> {
    if !host.is_dir(&candidate.path) {
        return None;
    }

    let flake_path = candidate.path.join("flake.nix");
    let traditional_path = candidate.path.join(candidate.traditional_entry);
    let has_flake = host.exists(&flake_path);
    let has_traditional = host.exists(&traditional_path);

    let layout = match (has_flake, has_traditional) {
        (true, true) => NixConfigLayout::Mixed,
        (true, false) => NixConfigLayout::Flake,
        (false, true) => NixConfigLayout::Traditional,
        (false, false) => return None,
    };

    let mut entry_points = Vec::new();
    if has_flake {
        entry_points.push(NixConfigEntry {
            file_name: "flake.nix".to_string(),
            path: flake_path,
        });
    }
    if has_traditional {
        entry_points.push(NixConfigEntry {
            file_name: candidate.traditional_entry.to_string(),
            path: traditional_path,
        });
    }

    Some(NixConfigRoot {
        root: ConfigRoot {
            id: candidate.id.to_string(),
            label: candidate.label.to_string(),
            path: candidate.path,
            read_only: candidate.read_only,
        },
        layout,
        entry_points,
    })
}

/// Finds every existing NixOS/Home Manager configuration root on this host.
///
/// Directories that exist but contain neither `flake.nix` nor their traditional
/// entry point are skipped: reporting them would claim a layout they do not have.
pub fn discover_config_roots(host: &dyn NixosHost) -> Vec<NixConfigRoot> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut roots = Vec::new();

    for candidate in candidates(host) {
        if !seen.insert(candidate.path.clone()) {
            continue;
        }
        if let Some(root) = inspect(host, candidate) {
            roots.push(root);
        }
    }

    roots
}

/// Returns the discovered root containing `path` (a root directory or one of
/// its entry points).
///
/// Used by build actions to decide between `--flake` and `-f`.
pub fn root_for_path(host: &dyn NixosHost, path: &Path) -> Option<NixConfigRoot> {
    let roots = discover_config_roots(host);

    if host.is_dir(path) {
        return roots.into_iter().find(|root| root.root.path == path);
    }

    roots
        .into_iter()
        .find(|root| root.entry_points.iter().any(|entry| entry.path == path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHost;

    #[test]
    fn discovers_traditional_flake_and_mixed_layouts() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/configuration.nix", "")
            .dir("/home/fixture/.config/home-manager")
            .file("/home/fixture/.config/home-manager/home.nix", "")
            .dir("/home/fixture/.config/nixos")
            .file("/home/fixture/.config/nixos/flake.nix", "")
            .file("/home/fixture/.config/nixos/configuration.nix", "");

        let roots = discover_config_roots(&host);

        assert_eq!(roots.len(), 3, "system, Home Manager, and user flake");

        assert_eq!(roots[0].root.id, "nixos-etc");
        assert_eq!(roots[0].root.path, PathBuf::from("/etc/nixos"));
        assert!(roots[0].root.read_only);
        assert_eq!(roots[0].layout, NixConfigLayout::Traditional);
        assert_eq!(roots[0].entry_points.len(), 1);
        assert_eq!(roots[0].entry_points[0].file_name, "configuration.nix");

        assert_eq!(roots[1].root.id, "home-manager");
        assert!(!roots[1].root.read_only);
        assert_eq!(roots[1].layout, NixConfigLayout::Traditional);
        assert_eq!(roots[1].entry_points[0].file_name, "home.nix");

        assert_eq!(roots[2].root.id, "nixos-user-flake");
        assert!(!roots[2].root.read_only);
        assert_eq!(roots[2].layout, NixConfigLayout::Mixed);
        assert_eq!(roots[2].entry_points.len(), 2);
        assert_eq!(roots[2].entry_points[0].file_name, "flake.nix");
        assert_eq!(roots[2].entry_points[1].file_name, "configuration.nix");
    }

    #[test]
    fn discovers_a_flake_only_system() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/flake.nix", "{ }");

        let roots = discover_config_roots(&host);

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].layout, NixConfigLayout::Flake);
        assert_eq!(roots[0].entry_points.len(), 1);
        assert_eq!(
            roots[0].entry_points[0].path,
            PathBuf::from("/etc/nixos/flake.nix")
        );
    }

    #[test]
    fn skips_directories_without_a_known_entry_point() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/configuration.nix", "")
            .dir("/home/fixture/.config/home-manager");

        let roots = discover_config_roots(&host);

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].root.id, "nixos-etc");
    }

    #[test]
    fn discovers_roots_under_a_custom_config_home() {
        let host = FixtureHost::new("/home/fixture")
            .with_config_home("/home/fixture/config")
            .dir("/home/fixture/config/home-manager")
            .file("/home/fixture/config/home-manager/flake.nix", "");

        let roots = discover_config_roots(&host);

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].root.id, "home-manager");
        assert_eq!(roots[0].layout, NixConfigLayout::Flake);
    }

    #[test]
    fn discovers_nothing_on_a_non_nixos_host() {
        let host = FixtureHost::new("/home/fixture").dir("/home/fixture/Documents");

        assert!(discover_config_roots(&host).is_empty());
    }

    #[test]
    fn resolves_the_root_of_a_file_inside_it() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/configuration.nix", "");

        let from_file = root_for_path(&host, Path::new("/etc/nixos/configuration.nix"));
        assert_eq!(
            from_file.map(|root| root.root.id),
            Some("nixos-etc".to_string())
        );
        assert!(root_for_path(&host, Path::new("/etc/nixos")).is_some());
        assert!(root_for_path(&host, Path::new("/tmp/other.nix")).is_none());
    }
}
