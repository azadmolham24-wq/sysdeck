//! Narrow host abstraction for everything the NixOS integration touches.
//!
//! Detection, discovery, validation, and builds only see a [`NixosHost`], never
//! the real filesystem or process table directly. That keeps the integration
//! testable with fixtures for system and user layouts without a NixOS machine.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use app_core::AppError;
use serde::Serialize;

/// Captured result of an external command.
///
/// Non-zero exit statuses are not errors: the caller decides what they mean.
/// Only a command that could not be started at all produces an [`AppError`].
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

    /// Human-readable exit status used in fallback error messages.
    pub fn status_label(&self) -> String {
        match self.status_code {
            Some(code) => format!("exit code {code}"),
            None => "terminated by a signal".to_string(),
        }
    }
}

/// Filesystem and process access required by the NixOS integration.
pub trait NixosHost: Send + Sync {
    /// Whether `path` exists (file, directory, or symlink).
    fn exists(&self, path: &Path) -> bool;
    /// Whether `path` exists and is a directory.
    fn is_dir(&self, path: &Path) -> bool;
    /// Reads `path` as UTF-8 text; used to compare saved flakes with buffers.
    fn read_to_string(&self, path: &Path) -> Result<String, AppError>;
    /// `$HOME`, used to find user-owned configuration roots.
    fn home_dir(&self) -> Option<PathBuf>;
    /// `$XDG_CONFIG_HOME` (absolute value only) or `$HOME/.config`.
    fn config_home(&self) -> Option<PathBuf>;
    /// Writes `content` to a fresh temporary file and returns its path.
    ///
    /// Validation never writes to the user's configuration file; unsaved
    /// buffers are parsed from a throwaway copy instead.
    fn stage_temp_file(&self, content: &str) -> Result<PathBuf, AppError>;
    /// Best-effort removal of a file created by [`NixosHost::stage_temp_file`].
    fn remove_temp_file(&self, path: &Path);
    /// Runs a command and captures its complete stdout, stderr, and exit status.
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<CommandOutput, AppError>;
}

/// [`NixosHost`] backed by the real filesystem and process table.
#[derive(Debug, Default)]
pub struct LiveNixosHost;

impl NixosHost for LiveNixosHost {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn read_to_string(&self, path: &Path) -> Result<String, AppError> {
        std::fs::read_to_string(path).map_err(AppError::Io)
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

    fn stage_temp_file(&self, content: &str) -> Result<PathBuf, AppError> {
        let dir = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let pid = std::process::id();

        for attempt in 0..8u32 {
            let path = dir.join(format!("sysdeck-nix-{pid}-{nanos}-{attempt}.nix"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    if let Err(err) = file.write_all(content.as_bytes()) {
                        drop(file);
                        let _ = std::fs::remove_file(&path);
                        return Err(AppError::Io(err));
                    }
                    return Ok(path);
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(AppError::Io(err)),
            }
        }

        Err(AppError::Io(std::io::Error::new(
            ErrorKind::AlreadyExists,
            "could not allocate a temporary Nix file",
        )))
    }

    fn remove_temp_file(&self, path: &Path) {
        let _ = std::fs::remove_file(path);
    }

    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<CommandOutput, AppError> {
        let mut command = Command::new(program);
        command.args(args);
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }

        let output = command.output().map_err(|err| {
            AppError::Integration(format!("failed to run `{program}`: {err}"))
        })?;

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
            program: "nixos-rebuild".to_string(),
            args: vec!["build".to_string(), "--flake".to_string()],
            status_code: Some(1),
            stdout: String::new(),
            stderr: String::new(),
        };

        assert_eq!(output.display_command(), "nixos-rebuild build --flake");
        assert_eq!(output.status_label(), "exit code 1");
        assert!(!output.success());
    }

    #[test]
    fn live_host_stages_and_removes_a_temporary_file() {
        let host = LiveNixosHost;
        let path = host
            .stage_temp_file("{ pkgs }: { }")
            .expect("temporary file should be created");

        assert_eq!(
            std::fs::read_to_string(&path).expect("temp file readable"),
            "{ pkgs }: { }"
        );

        host.remove_temp_file(&path);
        assert!(!path.exists());
    }

    #[test]
    fn live_host_reports_missing_programs() {
        let host = LiveNixosHost;
        let err = host
            .run("sysdeck-missing-nix-binary", &[], None)
            .expect_err("unknown program should fail to start");
        assert!(err.to_string().contains("failed to run"));
    }
}
