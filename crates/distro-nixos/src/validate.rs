//! NixOS validators registered with the shared configuration-testing framework.
//!
//! - [`NixConfigValidator`] parses a single `.nix` file with
//!   `nix-instantiate --parse`, using a temporary copy so unsaved editor
//!   buffers can be checked without rewriting the source file.
//! - [`NixFlakeCheckValidator`] evaluates/flake-checks the saved `flake.nix`
//!   with `nix flake check --no-build` from the flake's directory.
//!
//! Both are read-only: they never save, apply, reload, switch, or elevate.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::{
    AppError, ConfigValidator, Diagnostic, DiagnosticSeverity, ValidationReport,
};
use async_trait::async_trait;

use crate::host::{LiveNixosHost, NixosHost};

/// Validator id for the per-file Nix parser.
pub const NIX_PARSE_VALIDATOR_ID: &str = "nix-syntax";
/// Validator id for the flake check.
pub const NIX_FLAKE_CHECK_VALIDATOR_ID: &str = "nix-flake-check";

fn error_report(validator_id: &str, message: String) -> ValidationReport {
    ValidationReport {
        validator_id: validator_id.to_string(),
        valid: false,
        diagnostics: vec![Diagnostic {
            severity: DiagnosticSeverity::Error,
            line: 0,
            column: 0,
            message,
        }],
    }
}

/// Converts command stderr (or stdout when stderr is empty) into diagnostics.
///
/// Every non-empty line is kept verbatim so the UI can show the full output.
/// Lines carrying `at <file>:<line>:<column>` positions get those coordinates;
/// everything else is reported without a known position.
fn diagnostics_from_output(output: &crate::host::CommandOutput) -> Vec<Diagnostic> {
    let text = if output.stderr.trim().is_empty() {
        output.stdout.as_str()
    } else {
        output.stderr.as_str()
    };

    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();

    if lines.is_empty() {
        return vec![Diagnostic {
            severity: DiagnosticSeverity::Error,
            line: 0,
            column: 0,
            message: format!(
                "`{}` failed with {} and produced no output",
                output.display_command(),
                output.status_label()
            ),
        }];
    }

    lines
        .iter()
        .map(|line| {
            let (line_number, column) = parse_position(line).unwrap_or((0, 0));
            Diagnostic {
                severity: DiagnosticSeverity::Error,
                line: line_number,
                column,
                message: line.trim().to_string(),
            }
        })
        .collect()
}

/// Extracts `line:column` from Nix-style `at /path/file.nix:12:5:` output.
fn parse_position(line: &str) -> Option<(usize, usize)> {
    let marker = line.find(" at ")?;
    let location = line[marker + 4..].trim().trim_end_matches(':');
    let mut parts = location.rsplitn(3, ':');

    let column = parts.next()?.parse().ok()?;
    let line_number = parts.next()?.parse().ok()?;
    let file = parts.next()?;
    if file.trim().is_empty() {
        return None;
    }

    Some((line_number, column))
}

/// Parses `.nix` files with `nix-instantiate --parse`.
pub struct NixConfigValidator {
    host: Arc<dyn NixosHost>,
}

impl NixConfigValidator {
    pub fn new() -> Self {
        Self {
            host: Arc::new(LiveNixosHost),
        }
    }

    pub fn with_host(host: Arc<dyn NixosHost>) -> Self {
        Self { host }
    }
}

impl Default for NixConfigValidator {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ConfigValidator for NixConfigValidator {
    fn id(&self) -> &'static str {
        NIX_PARSE_VALIDATOR_ID
    }

    fn display_name(&self) -> &'static str {
        "Nix syntax"
    }

    fn supports(&self, path: &Path) -> bool {
        path.extension().and_then(|s| s.to_str()) == Some("nix")
    }

    async fn validate(
        &self,
        path: &Path,
        content: &str,
    ) -> Result<ValidationReport, AppError> {
        let temp = match self.host.stage_temp_file(content) {
            Ok(temp) => temp,
            Err(err) => {
                return Ok(error_report(
                    self.id(),
                    format!("could not stage a temporary copy of {}: {err}", path.display()),
                ));
            }
        };

        let args = vec!["--parse".to_string(), temp.display().to_string()];
        let result = self.host.run("nix-instantiate", &args, None);
        self.host.remove_temp_file(&temp);

        let output = match result {
            Ok(output) => output,
            Err(err) => return Ok(error_report(self.id(), err.to_string())),
        };

        if output.success() {
            return Ok(ValidationReport {
                validator_id: self.id().to_string(),
                valid: true,
                diagnostics: Vec::new(),
            });
        }

        Ok(ValidationReport {
            validator_id: self.id().to_string(),
            valid: false,
            diagnostics: diagnostics_from_output(&output),
        })
    }
}

/// Evaluates the saved `flake.nix` with `nix flake check --no-build`.
///
/// Flakes are evaluated from their directory on disk, so a buffer with unsaved
/// edits is reported as a warning instead of being silently checked as saved.
pub struct NixFlakeCheckValidator {
    host: Arc<dyn NixosHost>,
}

impl NixFlakeCheckValidator {
    pub fn new() -> Self {
        Self {
            host: Arc::new(LiveNixosHost),
        }
    }

    pub fn with_host(host: Arc<dyn NixosHost>) -> Self {
        Self { host }
    }

    fn working_dir(path: &Path) -> PathBuf {
        match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        }
    }
}

impl Default for NixFlakeCheckValidator {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ConfigValidator for NixFlakeCheckValidator {
    fn id(&self) -> &'static str {
        NIX_FLAKE_CHECK_VALIDATOR_ID
    }

    fn display_name(&self) -> &'static str {
        "Nix flake check"
    }

    fn supports(&self, path: &Path) -> bool {
        path.file_name().and_then(|s| s.to_str()) == Some("flake.nix")
    }

    async fn validate(
        &self,
        path: &Path,
        content: &str,
    ) -> Result<ValidationReport, AppError> {
        let mut warnings = Vec::new();

        if !self.host.exists(path) {
            return Ok(ValidationReport {
                validator_id: self.id().to_string(),
                valid: true,
                diagnostics: vec![Diagnostic {
                    severity: DiagnosticSeverity::Info,
                    line: 0,
                    column: 0,
                    message: format!(
                        "{} is not saved on disk yet, so flake checks were skipped.",
                        path.display()
                    ),
                }],
            });
        }

        match self.host.read_to_string(path) {
            Ok(saved) if saved != content => warnings.push(Diagnostic {
                severity: DiagnosticSeverity::Warning,
                line: 0,
                column: 0,
                message: format!(
                    "`nix flake check` evaluates the flake saved on disk; unsaved edits to {} were not included. Save the file and test again.",
                    path.display()
                ),
            }),
            Ok(_) => {}
            Err(err) => return Ok(error_report(self.id(), err.to_string())),
        }

        let working_dir = Self::working_dir(path);
        let args = vec![
            "flake".to_string(),
            "check".to_string(),
            "--no-build".to_string(),
        ];

        let output = match self
            .host
            .run("nix", &args, Some(working_dir.as_path()))
        {
            Ok(output) => output,
            Err(err) => return Ok(error_report(self.id(), err.to_string())),
        };

        if output.success() {
            return Ok(ValidationReport {
                validator_id: self.id().to_string(),
                valid: true,
                diagnostics: warnings,
            });
        }

        let mut diagnostics = warnings;
        diagnostics.extend(diagnostics_from_output(&output));

        Ok(ValidationReport {
            validator_id: self.id().to_string(),
            valid: false,
            diagnostics,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHost;

    #[test]
    fn parses_positions_from_nix_error_lines() {
        assert_eq!(
            parse_position("       at /tmp/x.nix:3:7:"),
            Some((3, 7))
        );
        assert_eq!(parse_position("error: undefined variable 'foo'"), None);
        assert_eq!(parse_position(" at :3:7:"), None);
    }

    #[tokio::test]
    async fn parses_unsaved_content_through_a_temporary_copy() {
        let host = FixtureHost::new("/home/fixture").command("nix-instantiate", "{ }", "", 0);
        let host = Arc::new(host);
        let validator = NixConfigValidator::with_host(host.clone());

        let report = validator
            .validate(Path::new("/home/fixture/configuration.nix"), "{ pkgs }: { }")
            .await
            .expect("parse report");

        assert!(report.valid);
        assert!(report.diagnostics.is_empty());
        assert_eq!(
            host.staged_files(),
            vec![("/fixture-tmp/nix-0.nix".into(), "{ pkgs }: { }".to_string())]
        );

        let runs = host.runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].program, "nix-instantiate");
        assert_eq!(runs[0].args[0], "--parse");
        assert_eq!(runs[0].args[1], "/fixture-tmp/nix-0.nix");
        assert_eq!(host.removed_files(), vec![PathBuf::from("/fixture-tmp/nix-0.nix")]);
    }

    #[tokio::test]
    async fn reports_parse_errors_with_line_and_column() {
        let stderr = "error: syntax error, unexpected end of file, expecting ';'\n       at /fixture-tmp/nix-0.nix:3:7:\n";
        let host = FixtureHost::new("/home/fixture").command("nix-instantiate", "", stderr, 1);
        let validator = NixConfigValidator::with_host(Arc::new(host));

        let report = validator
            .validate(Path::new("/home/fixture/configuration.nix"), "boot.loader")
            .await
            .expect("parse report");

        assert!(!report.valid);
        assert_eq!(report.diagnostics.len(), 2);
        assert_eq!(report.diagnostics[0].line, 0);
        assert!(report.diagnostics[0].message.contains("unexpected end of file"));
        assert_eq!(report.diagnostics[1].line, 3);
        assert_eq!(report.diagnostics[1].column, 7);
        assert_eq!(
            report.diagnostics[1].message,
            "at /fixture-tmp/nix-0.nix:3:7:"
        );
    }

    #[tokio::test]
    async fn reports_a_missing_nix_tool_instead_of_failing_the_run() {
        let host = FixtureHost::new("/home/fixture");
        let validator = NixConfigValidator::with_host(Arc::new(host));

        let report = validator
            .validate(Path::new("/home/fixture/configuration.nix"), "{}")
            .await
            .expect("parse report");

        assert!(!report.valid);
        assert_eq!(report.diagnostics.len(), 1);
        assert!(report.diagnostics[0].message.contains("nix-instantiate"));
    }

    #[tokio::test]
    async fn warns_when_flake_checks_use_the_saved_file() {
        let host = FixtureHost::new("/home/fixture")
            .dir("/home/fixture/.config/nixos")
            .file("/home/fixture/.config/nixos/flake.nix", "saved flake")
            .command("nix", "all checks passed", "", 0);
        let host = Arc::new(host);
        let validator = NixFlakeCheckValidator::with_host(host.clone());

        let report = validator
            .validate(
                Path::new("/home/fixture/.config/nixos/flake.nix"),
                "edited flake",
            )
            .await
            .expect("flake check report");

        assert!(report.valid);
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(
            report.diagnostics[0].severity,
            DiagnosticSeverity::Warning
        );
        assert!(report.diagnostics[0].message.contains("saved on disk"));

        let runs = host.runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].program, "nix");
        assert_eq!(
            runs[0].args,
            vec!["flake".to_string(), "check".to_string(), "--no-build".to_string()]
        );
        assert_eq!(
            runs[0].cwd,
            Some(PathBuf::from("/home/fixture/.config/nixos"))
        );
    }

    #[tokio::test]
    async fn reports_flake_check_failures_with_full_output() {
        let stderr = "error: flake 'path:/home/fixture/.config/nixos' does not provide attribute 'checks.x86_64-linux'";
        let host = FixtureHost::new("/home/fixture")
            .dir("/home/fixture/.config/nixos")
            .file("/home/fixture/.config/nixos/flake.nix", "saved flake")
            .command("nix", "", stderr, 1);
        let validator = NixFlakeCheckValidator::with_host(Arc::new(host));

        let report = validator
            .validate(Path::new("/home/fixture/.config/nixos/flake.nix"), "saved flake")
            .await
            .expect("flake check report");

        assert!(!report.valid);
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].severity, DiagnosticSeverity::Error);
        assert_eq!(report.diagnostics[0].message, stderr);
    }

    #[tokio::test]
    async fn skips_a_flake_that_is_not_saved_yet() {
        let host = FixtureHost::new("/home/fixture");
        let validator = NixFlakeCheckValidator::with_host(Arc::new(host));

        let report = validator
            .validate(Path::new("/home/fixture/.config/nixos/flake.nix"), "{ }")
            .await
            .expect("flake check report");

        assert!(report.valid);
        assert_eq!(report.diagnostics[0].severity, DiagnosticSeverity::Info);
        assert!(report.diagnostics[0].message.contains("skipped"));
    }

    #[test]
    fn validators_claim_only_their_own_files() {
        let parse = NixConfigValidator::default();
        assert!(parse.supports(Path::new("configuration.nix")));
        assert!(!parse.supports(Path::new("hyprland.conf")));
        assert_eq!(parse.display_name(), "Nix syntax");

        let flake = NixFlakeCheckValidator::default();
        assert!(flake.supports(Path::new("/etc/nixos/flake.nix")));
        assert!(!flake.supports(Path::new("/etc/nixos/configuration.nix")));
        assert_eq!(flake.display_name(), "Nix flake check");
    }
}
