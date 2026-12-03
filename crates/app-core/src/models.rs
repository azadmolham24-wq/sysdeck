use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Structured error serialized as `{ code, message }` across IPC boundaries.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("unsupported operation: {0}")]
    Unsupported(String),
    #[error("backup failed: {0}")]
    BackupFailed(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("integration error: {0}")]
    Integration(String),
}

impl AppError {
    /// Returns a stable machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::NotFound(_) => "NOT_FOUND",
            Self::PermissionDenied(_) => "PERMISSION_DENIED",
            Self::Unsupported(_) => "UNSUPPORTED",
            Self::BackupFailed(_) => "BACKUP_FAILED",
            Self::Io(_) => "IO_ERROR",
            Self::Integration(_) => "INTEGRATION_ERROR",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("AppError", 2)?;
        state.serialize_field("code", self.code())?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}

/// A discovered configuration root directory or file.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigRoot {
    pub id: String,
    pub label: String,
    pub path: PathBuf,
    pub read_only: bool,
}

/// Capabilities declared by a distribution integration.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DistroCapabilities {
    pub supports_generations: bool,
    pub supports_dry_build: bool,
    pub supports_switch: bool,
}

/// Metadata about a detected Linux distribution.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DistroInfo {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
}

/// High-level distro actions that produce a [`CommandPreview`] before execution.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DistroAction {
    DryCheck { target: PathBuf },
    Build { target: PathBuf },
    Switch { target: PathBuf },
}

/// Summary of a system generation (e.g. NixOS generations).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GenerationInfo {
    pub id: u64,
    pub label: String,
    pub current: bool,
}

/// Capabilities declared by a desktop environment / window manager integration.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopCapabilities {
    pub supports_live_state: bool,
    pub supports_reload: bool,
}

/// Metadata about a detected desktop environment or window manager.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopInfo {
    pub id: String,
    pub name: String,
    pub session_type: Option<String>,
}

/// Read-only runtime snapshot of the desktop environment.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopState {
    pub monitors: Vec<String>,
    pub active_workspace: Option<String>,
}

/// Two-phase command preview requiring explicit user confirmation before execution.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommandPreview {
    pub command: String,
    pub args: Vec<String>,
    pub requires_elevation: bool,
    pub description: String,
    pub working_dir: Option<PathBuf>,
}

/// Diagnostic severity emitted by a [`crate::ConfigValidator`].
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

/// A single configuration diagnostic with 1-based line/column coordinates.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// Result of running a [`crate::ConfigValidator`] on a file.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationReport {
    pub validator_id: String,
    pub valid: bool,
    pub diagnostics: Vec<Diagnostic>,
}

/// Metadata for a local configuration backup snapshot.
///
/// A snapshot is stored as `<id>.bak` (exact file bytes) plus `<id>.json`
/// (this metadata) inside the application backups directory.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupSnapshot {
    pub id: String,
    pub created_at: String,
    pub original_path: PathBuf,
    pub sha256: String,
    pub label: Option<String>,
    pub size_bytes: u64,
    /// Unix permission bits (`mode & 0o7777`) recorded at backup time, when available.
    pub permissions: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_error_serializes_code_and_message() {
        let err = AppError::InvalidInput("empty path".to_string());
        let json = serde_json::to_value(&err).expect("AppError should serialize");
        assert_eq!(json["code"], "INVALID_INPUT");
        assert_eq!(json["message"], "invalid input: empty path");
    }
}
