//! Hyprland detection: installed vs. running.
//!
//! The two questions are separate on purpose:
//!
//! - **Installed** means `hyprctl` could be started at all. A Hyprland install
//!   is still interesting when the session is not running (config editing works
//!   the same), so it must not be reported as "not detected".
//! - **Running** means `hyprctl version` actually reached a compositor. The
//!   `HYPRLAND_INSTANCE_SIGNATURE` variable alone is not proof: a stale value
//!   survives into unrelated shells after the session exits.
//!
//! Detection is read-only: it runs `hyprctl version` and reads environment
//! variables, nothing else.

use serde::Serialize;

use crate::host::HyprlandHost;

/// Result of probing for Hyprland, installed and running reported separately.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandDetection {
    /// `hyprctl` exists and can be executed.
    pub installed: bool,
    /// `hyprctl` reached a running Hyprland compositor.
    pub running: bool,
    /// Version parsed from `hyprctl version` output, when reachable.
    pub version: Option<String>,
    /// `$HYPRLAND_INSTANCE_SIGNATURE` of the session, when set.
    pub instance_signature: Option<String>,
    /// `$XDG_CURRENT_DESKTOP` as reported by the session.
    pub session_desktop: Option<String>,
    /// `$XDG_SESSION_TYPE` (e.g. `wayland`).
    pub session_type: Option<String>,
    /// Plain-language explanation of anything unexpected, shown in the UI.
    pub notes: Vec<String>,
}

/// Probes this host for Hyprland without changing anything.
pub fn detect_hyprland(host: &dyn HyprlandHost) -> HyprlandDetection {
    let instance_signature = host
        .env_var("HYPRLAND_INSTANCE_SIGNATURE")
        .filter(|value| !value.trim().is_empty());
    let session_desktop = host.env_var("XDG_CURRENT_DESKTOP");
    let session_type = host.env_var("XDG_SESSION_TYPE");

    let mut detection = HyprlandDetection {
        instance_signature,
        session_desktop: session_desktop.clone(),
        session_type,
        ..HyprlandDetection::default()
    };

    match host.run("hyprctl", &["version".to_string()]) {
        Ok(output) if output.success() => {
            detection.installed = true;
            detection.running = true;
            detection.version = parse_version(&output.stdout);
            if detection.instance_signature.is_none() {
                detection.notes.push(
                    "hyprctl reached a compositor, but HYPRLAND_INSTANCE_SIGNATURE is not set in this process; the instance signature is unknown.".to_string(),
                );
            }
        }
        Ok(output) => {
            // The binary exists (it started), but there is no compositor to talk to.
            detection.installed = true;
            let message = output
                .first_message_line()
                .unwrap_or_else(|| format!("hyprctl {}", output.status_label()));
            detection.notes.push(format!(
                "Hyprland is installed but not running for this process: `hyprctl version` failed ({}): {message}",
                output.status_label()
            ));
        }
        Err(err) => {
            let session_claims_hyprland = session_desktop
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case("hyprland"));
            if session_claims_hyprland || detection.instance_signature.is_some() {
                detection.notes.push(format!(
                    "The session reports Hyprland, but `hyprctl` could not be run, so runtime state cannot be queried: {err}"
                ));
            } else {
                detection.notes.push(format!(
                    "Hyprland was not detected: `hyprctl` could not be run: {err}"
                ));
            }
        }
    }

    if detection.installed && !detection.running {
        detection.notes.push(
            "Configuration files can still be inspected and tested while Hyprland is not running."
                .to_string(),
        );
    }

    detection
}

/// Parses the version from `hyprctl version` output.
///
/// Real output starts with `Hyprland 0.57.2 built from branch ...` and also has
/// a `Tag: v0.57.2, commits: -1` line; either form is accepted.
fn parse_version(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Tag: ") {
            let tag = rest.split(',').next().unwrap_or(rest).trim();
            let tag = tag.strip_prefix('v').unwrap_or(tag);
            if !tag.is_empty() {
                return Some(tag.to_string());
            }
        }
    }

    let first = stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let mut parts = first.split_whitespace();
    if parts.next()? != "Hyprland" {
        return None;
    }
    let version = parts.next()?;
    version
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
        .then(|| version.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHyprlandHost;

    const VERSION_OUTPUT: &str =
        "Hyprland 0.57.2 built from branch v0.57.2-b at commit abc clean.\n\
Date: 2026-11-09\n\
Tag: v0.57.2, commits: -1\n";

    fn running_host() -> FixtureHyprlandHost {
        FixtureHyprlandHost::new("/home/fixture")
            .env("HYPRLAND_INSTANCE_SIGNATURE", "abc_1_2")
            .env("XDG_CURRENT_DESKTOP", "Hyprland")
            .env("XDG_SESSION_TYPE", "wayland")
            .command("hyprctl", VERSION_OUTPUT, "", 0)
    }

    #[test]
    fn reports_an_installed_and_running_session() {
        let detection = detect_hyprland(&running_host());

        assert!(detection.installed);
        assert!(detection.running);
        assert_eq!(detection.version.as_deref(), Some("0.57.2"));
        assert_eq!(detection.instance_signature.as_deref(), Some("abc_1_2"));
        assert_eq!(detection.session_desktop.as_deref(), Some("Hyprland"));
        assert_eq!(detection.session_type.as_deref(), Some("wayland"));
        assert!(detection.notes.is_empty(), "{:?}", detection.notes);
    }

    #[test]
    fn reports_installed_but_not_running_with_the_real_message() {
        let host = FixtureHyprlandHost::new("/home/fixture").command(
            "hyprctl",
            "",
            "Couldn't connect to the Hyprland compositor\n",
            1,
        );

        let detection = detect_hyprland(&host);

        assert!(detection.installed, "hyprctl exists even without a session");
        assert!(!detection.running);
        assert!(detection.version.is_none());
        assert!(
            detection
                .notes
                .iter()
                .any(|note| note.contains("Couldn't connect to the Hyprland compositor")),
            "{:?}",
            detection.notes
        );
        assert!(detection
            .notes
            .iter()
            .any(|note| note.contains("can still be inspected")));
    }

    #[test]
    fn reports_not_installed_when_hyprctl_cannot_run() {
        let detection = detect_hyprland(&FixtureHyprlandHost::new("/home/fixture"));

        assert!(!detection.installed);
        assert!(!detection.running);
        assert!(detection
            .notes
            .iter()
            .any(|note| note.contains("was not detected")));
    }

    #[test]
    fn a_session_claim_does_not_make_it_installed() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .env("HYPRLAND_INSTANCE_SIGNATURE", "stale_1_2")
            .env("XDG_CURRENT_DESKTOP", "Hyprland");

        let detection = detect_hyprland(&host);

        assert!(!detection.installed);
        assert!(!detection.running);
        assert!(detection
            .notes
            .iter()
            .any(|note| note.contains("session reports Hyprland")));
    }

    #[test]
    fn parses_both_version_shapes() {
        assert_eq!(
            parse_version("Hyprland 0.41.2 built\nTag: v0.41.2, commits: 10\n").as_deref(),
            Some("0.41.2")
        );
        assert_eq!(
            parse_version("Tag: v0.50.0, commits: -1\n").as_deref(),
            Some("0.50.0")
        );
        assert_eq!(parse_version("unrelated output\n"), None);
    }
}
