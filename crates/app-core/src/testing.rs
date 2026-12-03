//! Read-only configuration testing framework.
//!
//! The framework runs every registered [`ConfigValidator`] that claims a file and
//! combines the results into one [`TestReport`]. It only ever reads the content it
//! is handed: it never writes files, runs commands, reloads a desktop, or switches
//! a system generation. A passing report therefore means "the static checks found no
//! problems", **not** "this configuration works at runtime".

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::models::{AppError, Diagnostic, DiagnosticSeverity};
use crate::traits::ConfigValidator;

/// One in-memory file to test.
///
/// `content` is whatever the caller has (an editor buffer or a saved file); the
/// framework never reads or writes the path itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestConfigInput {
    pub path: PathBuf,
    pub content: String,
}

impl TestConfigInput {
    pub fn new(path: impl Into<PathBuf>, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: content.into(),
        }
    }
}

/// A problem (or note) reported by one validator for one file.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationIssue {
    /// The file the issue belongs to, so multi-file reports stay unambiguous.
    pub file: PathBuf,
    pub validator_id: String,
    pub validator_name: String,
    pub severity: DiagnosticSeverity,
    /// 1-based line number, when the validator knew it.
    pub line: Option<usize>,
    /// 1-based column number, when the validator knew it.
    pub column: Option<usize>,
    /// Plain-language description of the problem.
    pub message: String,
}

impl ValidationIssue {
    fn from_diagnostic(
        file: &Path,
        validator_id: &str,
        validator_name: &str,
        diagnostic: Diagnostic,
    ) -> Self {
        // `Diagnostic` uses `0` for "unknown position"; the report uses `None`.
        let line = (diagnostic.line > 0).then_some(diagnostic.line);
        let column = (diagnostic.column > 0).then_some(diagnostic.column);
        Self {
            file: file.to_path_buf(),
            validator_id: validator_id.to_string(),
            validator_name: validator_name.to_string(),
            severity: diagnostic.severity,
            line,
            column,
            message: diagnostic.message,
        }
    }

    fn note(file: &Path, message: impl Into<String>) -> Self {
        Self {
            file: file.to_path_buf(),
            validator_id: "framework".to_string(),
            validator_name: "Test framework".to_string(),
            severity: DiagnosticSeverity::Info,
            line: None,
            column: None,
            message: message.into(),
        }
    }
}

/// One validator that ran on a file.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidatorSummary {
    pub id: String,
    pub name: String,
}

/// One file that was tested and the validators that ran on it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TestedFile {
    pub path: PathBuf,
    /// Validators that ran, in registration order (empty when none matched).
    pub validators: Vec<ValidatorSummary>,
}

/// Combined, read-only result of testing one or more files.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub tested_at_unix_secs: u64,
    pub files: Vec<TestedFile>,
    pub issues: Vec<ValidationIssue>,
    pub error_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    /// True when no validator reported an error. Warnings and notes still pass.
    pub passed: bool,
}

impl TestReport {
    fn new(files: Vec<TestedFile>, issues: Vec<ValidationIssue>, tested_at_unix_secs: u64) -> Self {
        let count = |severity: DiagnosticSeverity| {
            issues.iter().filter(|i| i.severity == severity).count()
        };
        let error_count = count(DiagnosticSeverity::Error);
        let warning_count = count(DiagnosticSeverity::Warning);
        let info_count = count(DiagnosticSeverity::Info);
        Self {
            tested_at_unix_secs,
            files,
            issues,
            error_count,
            warning_count,
            info_count,
            passed: error_count == 0,
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Options are not needed and are deliberately absent: there is nothing in this
/// framework that could write, reload, or switch anything.
async fn test_file(
    validators: &[Arc<dyn ConfigValidator>],
    file: &TestConfigInput,
    tested: &mut Vec<TestedFile>,
    issues: &mut Vec<ValidationIssue>,
) {
    let path = file.path.as_path();
    let matching: Vec<Arc<dyn ConfigValidator>> = validators
        .iter()
        .filter(|validator| validator.supports(path))
        .cloned()
        .collect();

    if matching.is_empty() {
        issues.push(ValidationIssue::note(
            path,
            "No registered validator knows this file type, so nothing was checked.",
        ));
        tested.push(TestedFile {
            path: file.path.clone(),
            validators: Vec::new(),
        });
        return;
    }

    let mut ran = Vec::with_capacity(matching.len());
    for validator in matching {
        let id = validator.id().to_string();
        let name = validator.display_name().to_string();
        ran.push(ValidatorSummary {
            id: id.clone(),
            name: name.clone(),
        });

        match validator.validate(path, &file.content).await {
            Ok(report) => {
                issues.extend(
                    report
                        .diagnostics
                        .into_iter()
                        .map(|diagnostic| {
                            ValidationIssue::from_diagnostic(path, &id, &name, diagnostic)
                        }),
                );
            }
            Err(err) => {
                // A validator that cannot finish is itself a problem to report,
                // never a reason to abort the other checks.
                issues.push(ValidationIssue {
                    file: file.path.clone(),
                    validator_id: id,
                    validator_name: name,
                    severity: DiagnosticSeverity::Error,
                    line: None,
                    column: None,
                    message: format!("The check could not run: {err}"),
                });
            }
        }
    }

    tested.push(TestedFile {
        path: file.path.clone(),
        validators: ran,
    });
}

/// Runs every matching validator over the given in-memory files.
///
/// Read-only by construction: it touches no filesystem, spawns no process, and
/// has no "apply", "reload", or "switch" step.
pub async fn test_configurations(
    validators: &[Arc<dyn ConfigValidator>],
    files: &[TestConfigInput],
) -> Result<TestReport, AppError> {
    if files.is_empty() {
        return Err(AppError::InvalidInput(
            "at least one file must be tested".to_string(),
        ));
    }

    let mut tested = Vec::with_capacity(files.len());
    let mut issues = Vec::new();

    for file in files {
        test_file(validators, file, &mut tested, &mut issues).await;
    }

    Ok(TestReport::new(tested, issues, now_unix_secs()))
}

/// A deliberately small built-in validator that proves the framework end to end.
///
/// It reports two things that are true for every line it looks at: an empty
/// configuration file, and lines with trailing spaces. It never claims a file is
/// valid merely because it has no diagnostics; that is simply "nothing found".
#[derive(Debug, Default)]
pub struct BasicTextValidator;

impl BasicTextValidator {
    pub const ID: &'static str = "basic-text";
}

#[async_trait::async_trait]
impl ConfigValidator for BasicTextValidator {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn display_name(&self) -> &'static str {
        "Basic text checks"
    }

    fn supports(&self, path: &Path) -> bool {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext, "nix" | "conf"))
    }

    async fn validate(
        &self,
        _path: &Path,
        content: &str,
    ) -> Result<crate::models::ValidationReport, AppError> {
        let mut diagnostics = Vec::new();

        if content.trim().is_empty() {
            diagnostics.push(Diagnostic {
                severity: DiagnosticSeverity::Warning,
                line: 1,
                column: 0,
                message: "This file is empty, so there is nothing to check.".to_string(),
            });
        } else {
            for (index, line) in content.lines().enumerate() {
                let trimmed = line.trim_end();
                if trimmed.len() != line.len() {
                    diagnostics.push(Diagnostic {
                        severity: DiagnosticSeverity::Warning,
                        line: index + 1,
                        column: 0,
                        message: format!(
                            "Line {} ends with spaces. Some configuration formats treat trailing spaces as part of the value.",
                            index + 1
                        ),
                    });
                }
            }
        }

        Ok(crate::models::ValidationReport {
            validator_id: self.id().to_string(),
            valid: diagnostics
                .iter()
                .all(|d| d.severity != DiagnosticSeverity::Error),
            diagnostics,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use crate::models::ValidationReport;
    use crate::registry::IntegrationRegistry;

    /// Validator used to model an integration registering its own checks.
    struct CountingValidator {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ConfigValidator for CountingValidator {
        fn id(&self) -> &'static str {
            "integration-counter"
        }

        fn display_name(&self) -> &'static str {
            "Integration counter"
        }

        fn supports(&self, path: &Path) -> bool {
            path.extension().and_then(|ext| ext.to_str()) == Some("nix")
        }

        async fn validate(
            &self,
            _path: &Path,
            _content: &str,
        ) -> Result<ValidationReport, AppError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(ValidationReport {
                validator_id: self.id().to_string(),
                valid: true,
                diagnostics: Vec::new(),
            })
        }
    }

    struct FailingValidator;

    #[async_trait]
    impl ConfigValidator for FailingValidator {
        fn id(&self) -> &'static str {
            "failing"
        }

        fn supports(&self, path: &Path) -> bool {
            path.file_name().and_then(|n| n.to_str()) == Some("broken.nix")
        }

        async fn validate(
            &self,
            _path: &Path,
            _content: &str,
        ) -> Result<ValidationReport, AppError> {
            Err(AppError::Integration("no parser available".to_string()))
        }
    }

    struct ErrorValidator;

    #[async_trait]
    impl ConfigValidator for ErrorValidator {
        fn id(&self) -> &'static str {
            "error-validator"
        }

        fn supports(&self, path: &Path) -> bool {
            path.file_name().and_then(|name| name.to_str()) == Some("hyprland.conf")
        }

        async fn validate(
            &self,
            _path: &Path,
            _content: &str,
        ) -> Result<ValidationReport, AppError> {
            Ok(ValidationReport {
                validator_id: self.id().to_string(),
                valid: false,
                diagnostics: vec![Diagnostic {
                    severity: DiagnosticSeverity::Error,
                    line: 4,
                    column: 2,
                    message: "Missing closing brace for this section.".to_string(),
                }],
            })
        }
    }

    #[tokio::test]
    async fn reports_no_issue_for_a_clean_file() {
        let report = test_configurations(
            &[Arc::new(BasicTextValidator)],
            &[TestConfigInput::new("flake.nix", "{\n  a = 1;\n}\n")],
        )
        .await
        .expect("report");

        assert!(report.passed);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].validators.len(), 1);
        assert_eq!(report.files[0].validators[0].id, BasicTextValidator::ID);
        assert_eq!(report.files[0].validators[0].name, "Basic text checks");
    }

    #[tokio::test]
    async fn reports_file_line_and_plain_message() {
        let report = test_configurations(
            &[Arc::new(BasicTextValidator)],
            &[TestConfigInput::new("/tmp/hyprland.conf", "a = 1\nb = 2   \n")],
        )
        .await
        .expect("report");

        assert!(report.passed, "warnings must not fail the report");
        assert_eq!(report.warning_count, 1);
        assert_eq!(report.error_count, 0);
        let issue = &report.issues[0];
        assert_eq!(issue.file, PathBuf::from("/tmp/hyprland.conf"));
        assert_eq!(issue.line, Some(2));
        assert_eq!(issue.severity, DiagnosticSeverity::Warning);
        assert_eq!(issue.validator_name, "Basic text checks");
        assert!(issue.message.contains("ends with spaces"), "{}", issue.message);
    }

    #[tokio::test]
    async fn reports_an_empty_file_without_a_line_number_error() {
        let report = test_configurations(
            &[Arc::new(BasicTextValidator)],
            &[TestConfigInput::new("empty.conf", "\n\n  \n")],
        )
        .await
        .expect("report");

        assert_eq!(report.warning_count, 1);
        assert_eq!(report.issues[0].line, Some(1));
        assert!(report.issues[0].message.contains("empty"));
    }

    #[tokio::test]
    async fn reports_files_without_a_matching_validator() {
        let report = test_configurations(
            &[Arc::new(BasicTextValidator)],
            &[TestConfigInput::new("notes.txt", "hello")],
        )
        .await
        .expect("report");

        assert!(report.passed);
        assert_eq!(report.info_count, 1);
        assert!(report.files[0].validators.is_empty());
        assert!(report.issues[0].message.contains("nothing was checked"));
    }

    #[tokio::test]
    async fn reports_validator_failures_as_errors() {
        let report = test_configurations(
            &[Arc::new(FailingValidator)],
            &[TestConfigInput::new("broken.nix", "x")],
        )
        .await
        .expect("report");

        assert!(!report.passed);
        assert_eq!(report.error_count, 1);
        let issue = &report.issues[0];
        assert_eq!(issue.validator_id, "failing");
        assert_eq!(issue.line, None);
        assert!(issue.message.starts_with("The check could not run"), "{}", issue.message);
    }

    #[tokio::test]
    async fn counts_errors_and_warnings_from_several_files() {
        let report = test_configurations(
            &[Arc::new(ErrorValidator), Arc::new(BasicTextValidator)],
            &[
                TestConfigInput::new("hyprland.conf", "a = 1  \n"),
                TestConfigInput::new("other.conf", "b = 2"),
            ],
        )
        .await
        .expect("report");

        assert!(!report.passed);
        assert_eq!(report.files.len(), 2);
        assert_eq!(report.error_count, 1);
        assert_eq!(report.warning_count, 1);
        let error = report
            .issues
            .iter()
            .find(|i| i.severity == DiagnosticSeverity::Error)
            .expect("error issue");
        assert_eq!(error.line, Some(4));
        assert_eq!(error.column, Some(2));
        assert_eq!(error.validator_name, "error-validator");
    }

    #[tokio::test]
    async fn runs_every_registered_validator_once_through_the_registry() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut registry = IntegrationRegistry::new();
        registry.register_validator(Arc::new(BasicTextValidator));
        registry.register_validator(Arc::new(CountingValidator {
            calls: calls.clone(),
        }));

        assert_eq!(
            registry.validators_for(Path::new("flake.nix")).len(),
            2,
            "both registered validators must claim a .nix file"
        );

        let report = test_configurations(
            registry.validators(),
            &[TestConfigInput::new("flake.nix", "a = 1;\n")],
        )
        .await
        .expect("report");

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(report.files[0].validators.len(), 2);
        assert_eq!(report.files[0].validators[1].name, "Integration counter");
        assert!(report.passed);
    }

    #[tokio::test]
    async fn rejects_an_empty_test_request() {
        let err = test_configurations(&[Arc::new(BasicTextValidator)], &[])
            .await
            .expect_err("empty request");
        assert_eq!(err.code(), "INVALID_INPUT");
    }
}
