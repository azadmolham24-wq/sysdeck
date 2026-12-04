//! Hyprland config validation registered with the shared testing framework.
//!
//! Validation is static and content-based: it checks the text handed to it and
//! never reads the config file, talks to the running compositor, reloads, or
//! applies anything. That makes it safe for unsaved editor buffers.
//!
//! - **Classic (`hyprlang`)** files are checked for block structure
//!   (`category { ... }`), `key = value` lines, terminated strings, and the
//!   minimum field count of a `bind`.
//! - **Lua** files are checked for balanced `{}`, `()`, `[]` and terminated
//!   strings. This is a structural check, not a Lua parser; it cannot prove a
//!   file evaluates correctly. Long-bracket strings (`[[ ... ]]`) are not
//!   understood.

use std::path::Path;

use app_core::{AppError, ConfigValidator, Diagnostic, DiagnosticSeverity, ValidationReport};
use async_trait::async_trait;

use crate::config::{self, HyprlandConfigFormat};

/// Validator id used in reports.
pub const HYPRLAND_VALIDATOR_ID: &str = "hyprland-config";

fn diagnostic(severity: DiagnosticSeverity, line: usize, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        severity,
        line,
        column: 0,
        message: message.into(),
    }
}

/// Static validator for both Hyprland config formats.
#[derive(Debug, Default)]
pub struct HyprlandConfigValidator;

impl HyprlandConfigValidator {
    pub const ID: &'static str = HYPRLAND_VALIDATOR_ID;
}

fn in_hypr_dir(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str().to_string_lossy() == "hypr")
}

fn is_hypr_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("hypr"))
}

#[async_trait]
impl ConfigValidator for HyprlandConfigValidator {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn display_name(&self) -> &'static str {
        "Hyprland config"
    }

    fn supports(&self, path: &Path) -> bool {
        let extension = path.extension().and_then(|ext| ext.to_str());
        if !matches!(extension, Some("conf") | Some("lua")) {
            return false;
        }
        is_hypr_name(path) || in_hypr_dir(path)
    }

    async fn validate(&self, path: &Path, content: &str) -> Result<ValidationReport, AppError> {
        let diagnostics = match HyprlandConfigFormat::from_path(path) {
            HyprlandConfigFormat::Classic => validate_classic(content),
            HyprlandConfigFormat::Lua => validate_lua(content),
        };

        let valid = !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error);

        Ok(ValidationReport {
            validator_id: self.id().to_string(),
            valid,
            diagnostics,
        })
    }
}

fn validate_classic(content: &str) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut blocks: Vec<(usize, String)> = Vec::new();

    for (index, raw) in content.lines().enumerate() {
        let line_number = index + 1;
        let line = config::strip_classic_comment(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if has_unterminated_quote(&line) {
            diagnostics.push(diagnostic(
                DiagnosticSeverity::Error,
                line_number,
                "unterminated quoted string on this line",
            ));
        }

        let (opens, closes) = brace_counts(&line);

        if trimmed == "}" {
            if blocks.pop().is_none() {
                diagnostics.push(diagnostic(
                    DiagnosticSeverity::Error,
                    line_number,
                    "unexpected `}` with no matching `{`",
                ));
            }
            continue;
        }

        if closes > opens && !trimmed.contains('{') {
            diagnostics.push(diagnostic(
                DiagnosticSeverity::Error,
                line_number,
                "unexpected `}` with no matching `{`",
            ));
            continue;
        }

        if trimmed.ends_with('{') {
            let name = trimmed
                .trim_end_matches('{')
                .trim()
                .trim_end_matches('=')
                .trim();
            if name.is_empty() {
                diagnostics.push(diagnostic(
                    DiagnosticSeverity::Error,
                    line_number,
                    "expected a block name before `{`, for example `general {`",
                ));
            } else {
                blocks.push((line_number, name.to_string()));
            }
            continue;
        }

        if opens > 0 && closes > 0 {
            // Inline block such as `general { gaps_in = 5 }`; structure is fine.
            continue;
        }

        let Some((key, value)) = trimmed.split_once('=') else {
            diagnostics.push(diagnostic(
                DiagnosticSeverity::Error,
                line_number,
                "expected `key = value` or `category {}`, found neither",
            ));
            continue;
        };

        let key = key.trim();
        let value = value.trim();

        if key.is_empty() {
            diagnostics.push(diagnostic(
                DiagnosticSeverity::Error,
                line_number,
                "missing setting name before `=`",
            ));
            continue;
        }

        if value.is_empty() {
            diagnostics.push(diagnostic(
                DiagnosticSeverity::Warning,
                line_number,
                format!("`{key}` has no value after `=`"),
            ));
        } else if key.to_ascii_lowercase().starts_with("bind") {
            let fields = value.split(',').count();
            if fields < 3 {
                diagnostics.push(diagnostic(
                    DiagnosticSeverity::Error,
                    line_number,
                    format!(
                        "`{key}` needs at least a modifier, a key, and a dispatcher separated by commas, found {fields} field(s)"
                    ),
                ));
            }
        }
    }

    for (line, name) in blocks.iter().rev() {
        diagnostics.push(diagnostic(
            DiagnosticSeverity::Error,
            *line,
            format!("block `{name}` opened here is never closed"),
        ));
    }

    diagnostics
}

/// Counts `{` and `}` outside quoted strings, so braces in a monitor name or a
/// bind command are not mistaken for block structure.
fn brace_counts(line: &str) -> (usize, usize) {
    let mut opens = 0;
    let mut closes = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for c in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if c == active {
                quote = None;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            continue;
        }
        match c {
            '{' => opens += 1,
            '}' => closes += 1,
            _ => {}
        }
    }

    (opens, closes)
}

fn has_unterminated_quote(line: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for c in line.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }
        match quote {
            Some(active) if c == active => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None => {}
        }
    }

    quote.is_some()
}

fn validate_lua(content: &str) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut quote: Option<(char, usize)> = None;
    let mut escaped = false;
    let mut line = 1;
    let mut chars = content.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\n' {
            if let Some((_, quoted_line)) = quote.take() {
                diagnostics.push(diagnostic(
                    DiagnosticSeverity::Error,
                    quoted_line,
                    format!("unterminated string starting on line {quoted_line}"),
                ));
            }
            line += 1;
            escaped = false;
            continue;
        }

        if escaped {
            escaped = false;
            continue;
        }

        if c == '\\' && quote.is_some() {
            escaped = true;
            continue;
        }

        if let Some((active, _)) = quote {
            if c == active {
                quote = None;
            }
            continue;
        }

        if c == '"' || c == '\'' {
            quote = Some((c, line));
            continue;
        }

        if c == '-' && chars.peek() == Some(&'-') {
            for next in chars.by_ref() {
                if next == '\n' {
                    line += 1;
                    break;
                }
            }
            continue;
        }

        match c {
            '{' | '(' | '[' => stack.push((c, line)),
            '}' | ')' | ']' => {
                let expected = match c {
                    '}' => '{',
                    ')' => '(',
                    _ => '[',
                };
                match stack.pop() {
                    Some((open, _)) if open == expected => {}
                    Some((open, open_line)) => {
                        diagnostics.push(diagnostic(
                            DiagnosticSeverity::Error,
                            line,
                            format!(
                                "closing `{c}` does not match `{open}` opened on line {open_line}"
                            ),
                        ));
                        // Keep the opener so later closers are not reported twice.
                        stack.push((open, open_line));
                    }
                    None => diagnostics.push(diagnostic(
                        DiagnosticSeverity::Error,
                        line,
                        format!("unexpected closing `{c}` with no matching opener"),
                    )),
                }
            }
            _ => {}
        }
    }

    if let Some((_, quoted_line)) = quote {
        diagnostics.push(diagnostic(
            DiagnosticSeverity::Error,
            quoted_line,
            format!("unterminated string starting on line {quoted_line}"),
        ));
    }

    for (open, open_line) in stack.iter().rev() {
        diagnostics.push(diagnostic(
            DiagnosticSeverity::Error,
            *open_line,
            format!("`{open}` opened here is never closed"),
        ));
    }

    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_CLASSIC: &str = "\
$mainMod = SUPER
general {
    gaps_in = 5
    border_size = 2
}
monitor = eDP-1, 2560x1600@165, 0x0, 1
bind = $mainMod, Q, exec, kitty
bindm = $mainMod, mouse:272, movewindow
windowrule = float, ^(pavucontrol)$
animation = windows, 1, 5, easeOut
";

    const VALID_LUA: &str = "\
hl.config({ general = { gaps_in = 5 } })
hl.monitor({ output = \"\", mode = \"preferred\" })
hl.bind(\"SUPER + Q\", hl.dsp.exec_cmd(\"kitty\"))
local rule = hl.window_rule({ match = { class = \"pavucontrol\" }, float = true })
";

    async fn validate(path: &str, content: &str) -> ValidationReport {
        HyprlandConfigValidator
            .validate(Path::new(path), content)
            .await
            .expect("validation should not fail")
    }

    #[tokio::test]
    async fn accepts_a_valid_classic_config() {
        let report = validate("/home/user/.config/hypr/hyprland.conf", VALID_CLASSIC).await;

        assert!(report.valid, "{:?}", report.diagnostics);
        assert!(report.diagnostics.is_empty());
        assert_eq!(report.validator_id, HYPRLAND_VALIDATOR_ID);
    }

    #[tokio::test]
    async fn reports_an_unclosed_block_at_its_opening_line() {
        let report = validate(
            "/home/user/.config/hypr/hyprland.conf",
            "general {\n    gaps_in = 5\n",
        )
        .await;

        assert!(!report.valid);
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].line, 1);
        assert!(report.diagnostics[0].message.contains("never closed"));
    }

    #[tokio::test]
    async fn reports_a_stray_closing_brace() {
        let report = validate("/home/user/.config/hypr/hyprland.conf", "}\ngeneral {\n}\n").await;

        assert!(!report.valid);
        assert!(report.diagnostics.iter().any(
            |diagnostic| diagnostic.line == 1 && diagnostic.message.contains("unexpected `}`")
        ));
    }

    #[tokio::test]
    async fn reports_a_line_without_key_value_separator() {
        let report = validate(
            "/home/user/.config/hypr/hyprland.conf",
            "general {\n    this is not a setting\n}\n",
        )
        .await;

        assert!(!report.valid);
        assert!(report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.line == 2
                && diagnostic.message.contains("expected `key = value`")));
    }

    #[tokio::test]
    async fn reports_a_bind_with_too_few_fields() {
        let report = validate("/home/user/.config/hypr/hyprland.conf", "bind = SUPER, Q\n").await;

        assert!(!report.valid);
        assert!(report.diagnostics[0].message.contains("dispatch"));
    }

    #[tokio::test]
    async fn warns_about_an_empty_value_without_failing() {
        let report = validate("/home/user/.config/hypr/hyprland.conf", "monitor =\n").await;

        assert!(report.valid, "a warning is not an error");
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(report.diagnostics[0].severity, DiagnosticSeverity::Warning);
        assert!(report.diagnostics[0].message.contains("no value"));
    }

    #[tokio::test]
    async fn reports_an_unterminated_classic_string() {
        let report = validate(
            "/home/user/.config/hypr/hyprland.conf",
            "monitor = \"eDP-1, preferred, auto, 1\n",
        )
        .await;

        assert!(!report.valid);
        assert!(report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("unterminated quoted string")));
    }

    #[tokio::test]
    async fn accepts_a_valid_lua_config() {
        let report = validate("/home/user/.config/hypr/hyprland.lua", VALID_LUA).await;

        assert!(report.valid, "{:?}", report.diagnostics);
        assert!(report.diagnostics.is_empty());
    }

    #[tokio::test]
    async fn reports_unbalanced_lua_delimiters() {
        let report = validate(
            "/home/user/.config/hypr/hyprland.lua",
            "hl.monitor({ output = \"\", mode = \"preferred\"\n",
        )
        .await;

        assert!(!report.valid);
        assert_eq!(
            report.diagnostics.len(),
            2,
            "two unclosed opening delimiters"
        );
        assert!(report.diagnostics.iter().all(|d| d.line == 1));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("`{` opened here is never closed")));
    }

    #[tokio::test]
    async fn reports_a_stray_lua_closer_and_a_bad_match() {
        let stray = validate("/home/user/.config/hypr/hyprland.lua", "hl.bind(\"Q\") )\n").await;
        assert!(!stray.valid);
        assert!(stray
            .diagnostics
            .iter()
            .any(|d| d.message.contains("no matching opener")));

        let mismatch = validate("/home/user/.config/hypr/hyprland.lua", "f({ )\n").await;
        assert!(!mismatch.valid);
        assert!(mismatch
            .diagnostics
            .iter()
            .any(|d| d.message.contains("does not match")));
    }

    #[tokio::test]
    async fn reports_an_unterminated_lua_string() {
        let report = validate(
            "/home/user/.config/hypr/hyprland.lua",
            "hl.bind(\"SUPER + Q, hl.dsp.exec_cmd(\"kitty\"))\n",
        )
        .await;

        assert!(!report.valid);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("unterminated string")));
    }

    #[tokio::test]
    async fn ignores_comments_and_quoted_braces() {
        let report = validate(
            "/home/user/.config/hypr/hyprland.conf",
            "# general {\nbind = SUPER, Q, exec, kitty\nmonitor = \"my } screen\", preferred, auto, 1\n",
        )
        .await;

        assert!(report.valid, "{:?}", report.diagnostics);
    }

    #[test]
    fn claims_hyprland_files_in_both_formats() {
        let validator = HyprlandConfigValidator;

        assert!(validator.supports(Path::new("/home/user/.config/hypr/hyprland.conf")));
        assert!(validator.supports(Path::new("/home/user/.config/hypr/hyprland.lua")));
        assert!(validator.supports(Path::new("/home/user/.config/hypr/conf/monitors.conf")));
        assert!(!validator.supports(Path::new("/etc/nixos/configuration.nix")));
        assert!(!validator.supports(Path::new("/home/user/notes.txt")));
        assert!(!validator.supports(Path::new("/home/user/hyprland.json")));
        assert_eq!(validator.display_name(), "Hyprland config");
    }

    #[tokio::test]
    async fn works_through_the_shared_testing_framework() {
        use std::sync::Arc;

        use app_core::testing::{test_configurations, TestConfigInput};

        let report = test_configurations(
            &[Arc::new(HyprlandConfigValidator)],
            &[TestConfigInput::new(
                "/home/user/.config/hypr/hyprland.conf",
                "general {\n",
            )],
        )
        .await
        .expect("report");

        assert!(!report.passed);
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].validators[0].id, HYPRLAND_VALIDATOR_ID);
        assert_eq!(
            report.issues[0].file.display().to_string(),
            "/home/user/.config/hypr/hyprland.conf"
        );
        assert_eq!(report.issues[0].line, Some(1));
    }
}
