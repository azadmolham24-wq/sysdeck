//! Narrow host abstraction for everything the Hyprland integration touches.
//!
//! Detection, config discovery, and validation only see a [`HyprlandHost`],
//! never the real filesystem or process table directly. That keeps the module
//! testable with fixture layouts instead of a live Hyprland session, and keeps
//! it independent of the NixOS integration (this crate depends only on
//! `app-core`).

use std::path::{Path, PathBuf};
use std::process::Command;

use app_core::AppError;
use serde::Serialize;

/// Captured result of an external command.
///
/// A non-zero exit status is not an error: "not running" and "not installed"
/// look different and the caller decides what each means. Only a program that
/// could not be started at all produces an [`AppError`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandOutput {
    pub program: String,
    pub args: Vec<String>,
    /// `None` when the process was terminated by a signal.
    pub status_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.status_code == Some(0)
    }

    /// Renders the command exactly as it was run, for display next to output.
    pub fn display_command(&self) -> String {
        let mut command = self.program.clone();
        for arg in &self.args {
            command.push(' ');
            command.push_str(arg);
        }
        command
    }

    /// Human-readable exit status used in messages about failed queries.
    pub fn status_label(&self) -> String {
        match self.status_code {
            Some(code) => format!("exit code {code}"),
            None => "terminated by a signal".to_string(),
        }
    }

    /// First non-empty line of stderr, falling back to stdout.
    ///
    /// `hyprctl` reports "Couldn't connect to the Hyprland compositor" on stderr,
    /// which is the useful part to show when the session is not running.
    pub fn first_message_line(&self) -> Option<String> {
        self.stderr
            .lines()
            .chain(self.stdout.lines())
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string)
    }
}

/// Filesystem, environment, and process access required by the integration.
pub trait HyprlandHost: Send + Sync {
    /// Whether `path` exists (file, directory, or symlink).
    fn exists(&self, path: &Path) -> bool;
    /// Whether `path` exists and is a directory.
    fn is_dir(&self, path: &Path) -> bool;
    /// Reads `path` as UTF-8 text.
    fn read_to_string(&self, path: &Path) -> Result<String, AppError>;
    /// File size in bytes, or `None` when it cannot be read.
    fn file_size(&self, path: &Path) -> Option<u64>;
    /// `$HOME`, used to resolve `~` in `source` directives and config roots.
    fn home_dir(&self) -> Option<PathBuf>;
    /// `$XDG_CONFIG_HOME` (absolute value only) or `$HOME/.config`.
    fn config_home(&self) -> Option<PathBuf>;
    /// Reads an environment variable used by detection.
    fn env_var(&self, key: &str) -> Option<String>;
    /// Runs a read-only query and captures its complete output.
    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, AppError>;
}

/// [`HyprlandHost`] backed by the real filesystem and process table.
#[derive(Debug, Default)]
pub struct LiveHyprlandHost;

impl HyprlandHost for LiveHyprlandHost {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn read_to_string(&self, path: &Path) -> Result<String, AppError> {
        std::fs::read_to_string(path).map_err(AppError::Io)
    }

    fn file_size(&self, path: &Path) -> Option<u64> {
        std::fs::metadata(path).ok().map(|meta| meta.len())
    }

    fn home_dir(&self) -> Option<PathBuf> {
        std::env::var_os("HOME").map(PathBuf::from)
    }

    fn config_home(&self) -> Option<PathBuf> {
        if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                return Some(path);
            }
        }
        self.home_dir().map(|home| home.join(".config"))
    }

    fn env_var(&self, key: &str) -> Option<String> {
        std::env::var(key).ok()
    }

    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, AppError> {
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|err| AppError::Integration(format!("failed to run `{program}`: {err}")))?;

        Ok(CommandOutput {
            program: program.to_string(),
            args: args.to_vec(),
            status_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_exact_command_and_status() {
        let output = CommandOutput {
            program: "hyprctl".to_string(),
            args: vec!["-j".to_string(), "monitors".to_string()],
            status_code: Some(1),
            stdout: String::new(),
            stderr: "Couldn't connect to the Hyprland compositor\n".to_string(),
        };

        assert_eq!(output.display_command(), "hyprctl -j monitors");
        assert_eq!(output.status_label(), "exit code 1");
        assert_eq!(
            output.first_message_line().as_deref(),
            Some("Couldn't connect to the Hyprland compositor")
        );
        assert!(!output.success());
    }

    #[test]
    fn live_host_reports_missing_programs() {
        let host = LiveHyprlandHost;
        let err = host
            .run("sysdeck-missing-hypr-binary", &[])
            .expect_err("unknown program should fail to start");
        assert!(err.to_string().contains("failed to run"));
    }
}
