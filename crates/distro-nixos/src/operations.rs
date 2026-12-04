//! NixOS system generations and controlled system operations.
//!
//! Listing generations is read-only. `switch` and `--rollback` mutate the
//! running system, so they are split into two explicit steps:
//!
//! 1. [`NixosOperations::prepare`] builds a [`PendingOperation`] containing the
//!    exact [`CommandPreview`] (`sudo -n …` included). It never runs anything.
//! 2. [`NixosOperations::confirm`] consumes that pending operation and runs
//!    exactly the previewed command. Only an explicit confirmation dialog in
//!    the UI reaches this method; nothing else calls it.
//!
//! Elevation uses the user's normal `sudo`, never silently: the preview is the
//! literal command, and `-n` guarantees sudo can never block on a hidden
//! password prompt. When sudo needs a password it fails immediately, the full
//! stderr is returned with [`OperationRun::elevation_denied`] set, and the user
//! authenticates in a visible terminal (`sudo -v`) before confirming again.
//! SysDeck never reads, stores, or forwards a password.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use app_core::{AppError, CommandPreview, GenerationInfo};
use serde::{Deserialize, Serialize};

use crate::actions::operation_preview;
use crate::discover::{discover_config_roots, NixConfigRoot};
use crate::host::{CommandOutput, NixosHost};

/// Profile whose generations are listed. Also distinguishes a NixOS host from
/// a plain Linux host without running a command.
pub const SYSTEM_PROFILE: &str = "/nix/var/nix/profiles/system";

/// A system-mutating request. Creating one never runs anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SystemOperation {
    /// Activate the configuration discovered at `target`.
    Switch { target: PathBuf },
    /// Switch the running system back to the previous generation.
    Rollback,
}

/// Runs one external command. This is the seam tests replace with a mock.
pub trait SystemExecutor: Send + Sync {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<CommandOutput, AppError>;
}

/// [`SystemExecutor`] that runs real processes through the injected host.
pub struct HostExecutor {
    host: Arc<dyn NixosHost>,
}

impl HostExecutor {
    pub fn new(host: Arc<dyn NixosHost>) -> Self {
        Self { host }
    }
}

impl SystemExecutor for HostExecutor {
    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<CommandOutput, AppError> {
        self.host.run(program, args, cwd)
    }
}

/// A previewed operation that has not run yet.
///
/// The UI shows `preview` to the user and returns `id` to
/// [`NixosOperations::confirm`] only after explicit confirmation.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PendingOperation {
    pub id: String,
    pub operation: SystemOperation,
    pub preview: CommandPreview,
}

/// Result of a confirmed operation, including complete output.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationRun {
    /// The exact command that was run.
    pub preview: CommandPreview,
    /// Complete stdout, stderr, and exit status, unfiltered.
    pub output: CommandOutput,
    /// `sudo -n` could not authenticate, so nothing ran.
    ///
    /// SysDeck never prompts for a password; the user authenticates in a
    /// visible terminal and confirms again.
    pub elevation_denied: bool,
}

/// Generations and confirmed system operations.
pub struct NixosOperations {
    host: Arc<dyn NixosHost>,
    executor: Arc<dyn SystemExecutor>,
    /// At most one operation may wait for confirmation; preparing a new one
    /// invalidates the previous preview.
    pending: Mutex<Option<PendingOperation>>,
    next_id: AtomicU64,
}

impl NixosOperations {
    /// Uses the real process table.
    pub fn new(host: Arc<dyn NixosHost>) -> Self {
        let executor = Arc::new(HostExecutor::new(host.clone()));
        Self::with_executor(host, executor)
    }

    /// Uses an injected executor (a mock in tests).
    pub fn with_executor(host: Arc<dyn NixosHost>, executor: Arc<dyn SystemExecutor>) -> Self {
        Self {
            host,
            executor,
            pending: Mutex::new(None),
            next_id: AtomicU64::new(0),
        }
    }

    /// Discovered configuration roots, for choosing a switch target.
    pub fn config_roots(&self) -> Vec<NixConfigRoot> {
        discover_config_roots(self.host.as_ref())
    }

    /// Lists system generations. Read-only; runs no mutating command.
    pub fn list_generations(&self) -> Result<Vec<GenerationInfo>, AppError> {
        list_generations(self.host.as_ref())
    }

    /// Previews an operation without executing it.
    pub fn prepare(&self, operation: SystemOperation) -> Result<PendingOperation, AppError> {
        let preview = operation_preview(self.host.as_ref(), &operation)?;
        let next = self.next_id.fetch_add(1, Ordering::SeqCst) + 1;

        let pending = PendingOperation {
            id: format!("nixos-op-{next}"),
            operation,
            preview,
        };

        *self.pending_guard() = Some(pending.clone());
        Ok(pending)
    }

    /// Runs exactly the previewed command of a pending operation.
    ///
    /// The pending operation is consumed first, so it can never run twice and a
    /// stale or unknown id fails without touching the system.
    pub fn confirm(&self, id: &str) -> Result<OperationRun, AppError> {
        let pending = {
            let mut slot = self.pending_guard();
            match slot.take() {
                Some(pending) if pending.id == id => pending,
                Some(other) => {
                    *slot = Some(other);
                    return Err(not_pending(id));
                }
                None => return Err(not_pending(id)),
            }
        };

        let output = self.executor.run(
            &pending.preview.command,
            &pending.preview.args,
            pending.preview.working_dir.as_deref(),
        )?;

        let elevation_denied = sudo_elevation_denied(&output);

        Ok(OperationRun {
            preview: pending.preview,
            output,
            elevation_denied,
        })
    }

    fn pending_guard(&self) -> std::sync::MutexGuard<'_, Option<PendingOperation>> {
        // A poisoned lock only means a previous caller panicked; the slot itself
        // is still consistent, so recovery is safe.
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn not_pending(id: &str) -> AppError {
    AppError::NotFound(format!(
        "no pending NixOS operation `{id}`; confirm an operation only from its fresh confirmation dialog"
    ))
}

/// Lists system generations with `nixos-rebuild list-generations --json`.
///
/// That subcommand is read-only and works as the normal user, unlike
/// `nix-env --profile /nix/var/nix/profiles/system --list-generations`, which
/// needs write access to the root-owned profile lock.
///
/// A host without a system profile (not NixOS) has no generations; that is an
/// empty list, not an error. A failing command is an error that carries the
/// full command and stderr.
pub fn list_generations(host: &dyn NixosHost) -> Result<Vec<GenerationInfo>, AppError> {
    if !host.exists(Path::new(SYSTEM_PROFILE)) {
        return Ok(Vec::new());
    }

    let args = vec!["list-generations".to_string(), "--json".to_string()];
    let output = host.run("nixos-rebuild", &args, None)?;

    if !output.success() {
        return Err(AppError::Integration(format!(
            "`{}` failed with {}: {}",
            output.display_command(),
            output.status_label(),
            output.stderr
        )));
    }

    parse_generations(&output.stdout)
}

/// Parses `nixos-rebuild list-generations --json` output.
///
/// Only fields SysDeck shows are read; unknown fields are ignored so a newer
/// NixOS that adds columns keeps working. `current` always comes from the
/// command, never from guessing the highest generation.
pub fn parse_generations(json: &str) -> Result<Vec<GenerationInfo>, AppError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RawGeneration {
        generation: u64,
        date: String,
        #[serde(default)]
        nixos_version: Option<String>,
        #[serde(default)]
        kernel_version: Option<String>,
        #[serde(default)]
        current: bool,
    }

    let raw: Vec<RawGeneration> = serde_json::from_str(json).map_err(|err| {
        AppError::Integration(format!(
            "could not parse `nixos-rebuild list-generations --json` output: {err}"
        ))
    })?;

    let mut generations: Vec<GenerationInfo> = raw
        .into_iter()
        .map(|generation| {
            let mut label = generation.date;
            if let Some(version) = generation.nixos_version.filter(|v| !v.is_empty()) {
                label.push_str(&format!(" · NixOS {version}"));
            }
            if let Some(kernel) = generation.kernel_version.filter(|v| !v.is_empty()) {
                label.push_str(&format!(" · kernel {kernel}"));
            }

            GenerationInfo {
                id: generation.generation,
                label,
                current: generation.current,
            }
        })
        .collect();

    generations.sort_by_key(|generation| generation.id);
    Ok(generations)
}

/// Whether sudo refused to elevate because it has no cached credentials.
fn sudo_elevation_denied(output: &CommandOutput) -> bool {
    if output.program != "sudo" || output.success() {
        return false;
    }

    let stderr = output.stderr.to_ascii_lowercase();
    [
        "a password is required",
        "no password was provided",
        "no askpass program specified",
        "must have a tty",
    ]
    .iter()
    .any(|needle| stderr.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Mutex;

    use crate::fixtures::FixtureHost;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct RecordedCall {
        program: String,
        args: Vec<String>,
        cwd: Option<PathBuf>,
    }

    /// Mocked [`SystemExecutor`]: records every call and returns canned output.
    struct MockExecutor {
        stdout: String,
        stderr: String,
        status_code: Option<i32>,
        calls: Mutex<Vec<RecordedCall>>,
    }

    impl MockExecutor {
        fn new(stdout: &str, stderr: &str, status_code: i32) -> Arc<Self> {
            Arc::new(Self {
                stdout: stdout.to_string(),
                stderr: stderr.to_string(),
                status_code: Some(status_code),
                calls: Mutex::new(Vec::new()),
            })
        }

        fn succeeding() -> Arc<Self> {
            Self::new("switching to system generation 12\n", "", 0)
        }

        fn calls(&self) -> Vec<RecordedCall> {
            self.calls.lock().expect("calls lock").clone()
        }
    }

    impl SystemExecutor for MockExecutor {
        fn run(
            &self,
            program: &str,
            args: &[String],
            cwd: Option<&Path>,
        ) -> Result<CommandOutput, AppError> {
            self.calls.lock().expect("calls lock").push(RecordedCall {
                program: program.to_string(),
                args: args.to_vec(),
                cwd: cwd.map(Path::to_path_buf),
            });

            Ok(CommandOutput {
                program: program.to_string(),
                args: args.to_vec(),
                status_code: self.status_code,
                stdout: self.stdout.clone(),
                stderr: self.stderr.clone(),
            })
        }
    }

    fn nixos_host() -> FixtureHost {
        FixtureHost::new("/home/fixture")
            .dir("/etc/nixos")
            .file("/etc/nixos/flake.nix", "")
            .file("/nix/var/nix/profiles/system", "")
    }

    fn operations(executor: Arc<MockExecutor>) -> NixosOperations {
        NixosOperations::with_executor(Arc::new(nixos_host()), executor)
    }

    fn switch() -> SystemOperation {
        SystemOperation::Switch {
            target: PathBuf::from("/etc/nixos"),
        }
    }

    #[test]
    fn prepares_the_exact_elevated_command_without_running_it() {
        let executor = MockExecutor::succeeding();
        let ops = operations(executor.clone());

        let pending = ops.prepare(switch()).expect("preview");

        assert_eq!(pending.preview.command, "sudo");
        assert_eq!(
            pending.preview.args,
            vec![
                "-n",
                "nixos-rebuild",
                "switch",
                "--flake",
                "/etc/nixos"
            ]
        );
        assert!(pending.preview.requires_elevation);
        assert_eq!(
            pending.preview.working_dir,
            Some(PathBuf::from("/etc/nixos"))
        );
        assert!(pending.id.starts_with("nixos-op-"));
        assert!(
            executor.calls().is_empty(),
            "preparing must never execute anything"
        );
    }

    #[test]
    fn confirming_runs_exactly_the_previewed_command() {
        let executor = MockExecutor::succeeding();
        let ops = operations(executor.clone());

        let pending = ops.prepare(switch()).expect("preview");
        let run = ops.confirm(&pending.id).expect("confirmed run");

        assert_eq!(
            executor.calls(),
            vec![RecordedCall {
                program: pending.preview.command.clone(),
                args: pending.preview.args.clone(),
                cwd: pending.preview.working_dir.clone(),
            }]
        );
        assert_eq!(run.preview, pending.preview);
        assert_eq!(run.output.stdout, "switching to system generation 12\n");
        assert_eq!(run.output.status_code, Some(0));
        assert!(!run.elevation_denied);
    }

    #[test]
    fn confirming_requires_a_prepared_operation() {
        let executor = MockExecutor::succeeding();
        let ops = operations(executor.clone());

        let err = ops.confirm("nixos-op-404").expect_err("nothing prepared");

        assert_eq!(err.code(), "NOT_FOUND");
        assert!(executor.calls().is_empty());
    }

    #[test]
    fn a_pending_operation_can_only_be_confirmed_once() {
        let executor = MockExecutor::succeeding();
        let ops = operations(executor.clone());

        let pending = ops.prepare(switch()).expect("preview");
        ops.confirm(&pending.id).expect("first confirmation");

        let err = ops.confirm(&pending.id).expect_err("second confirmation");
        assert_eq!(err.code(), "NOT_FOUND");
        assert_eq!(executor.calls().len(), 1, "the command ran exactly once");
    }

    #[test]
    fn preparing_a_new_operation_invalidates_the_previous_preview() {
        let executor = MockExecutor::succeeding();
        let ops = operations(executor.clone());

        let stale = ops.prepare(switch()).expect("first preview");
        ops.prepare(SystemOperation::Rollback).expect("second preview");

        let err = ops.confirm(&stale.id).expect_err("stale id");
        assert_eq!(err.code(), "NOT_FOUND");
        assert!(executor.calls().is_empty());
    }

    #[test]
    fn rollback_preview_is_elevated_and_described_as_a_rollback() {
        let executor = MockExecutor::succeeding();
        let ops = operations(executor.clone());

        let pending = ops.prepare(SystemOperation::Rollback).expect("preview");
        assert_eq!(pending.preview.command, "sudo");
        assert_eq!(
            pending.preview.args,
            vec!["-n", "nixos-rebuild", "switch", "--rollback"]
        );
        assert_eq!(pending.preview.working_dir, None);
        assert!(pending.preview.description.to_lowercase().contains("rollback"));

        ops.confirm(&pending.id).expect("confirmed rollback");
        assert_eq!(executor.calls().len(), 1);
        assert_eq!(executor.calls()[0].args[3], "--rollback");
    }

    #[test]
    fn reports_sudo_authentication_failures_without_losing_output() {
        let stderr = "sudo: a password is required\n";
        let executor = MockExecutor::new("", stderr, 1);
        let ops = operations(executor);

        let pending = ops.prepare(switch()).expect("preview");
        let run = ops.confirm(&pending.id).expect("run result");

        assert!(run.elevation_denied, "sudo could not authenticate");
        assert_eq!(run.output.status_code, Some(1));
        assert_eq!(run.output.stderr, stderr, "stderr is preserved in full");
    }

    #[test]
    fn plain_failures_are_not_reported_as_elevation_denials() {
        let executor = MockExecutor::new("", "error: flake does not exist\n", 1);
        let ops = operations(executor);

        let pending = ops.prepare(switch()).expect("preview");
        let run = ops.confirm(&pending.id).expect("run result");

        assert!(!run.elevation_denied);
        assert_eq!(run.output.status_code, Some(1));
        assert!(run.output.stderr.contains("flake does not exist"));
    }

    #[test]
    fn rejects_unknown_and_home_manager_targets_before_preparing() {
        let executor = MockExecutor::succeeding();
        let host = FixtureHost::new("/home/fixture")
            .dir("/home/fixture/.config/home-manager")
            .file("/home/fixture/.config/home-manager/home.nix", "");
        let ops = NixosOperations::with_executor(Arc::new(host), executor.clone());

        let home_manager = SystemOperation::Switch {
            target: PathBuf::from("/home/fixture/.config/home-manager"),
        };
        assert_eq!(
            ops.prepare(home_manager).expect_err("unsupported").code(),
            "UNSUPPORTED"
        );

        let unknown = SystemOperation::Switch {
            target: PathBuf::from("/tmp/unknown"),
        };
        assert_eq!(
            ops.prepare(unknown).expect_err("invalid").code(),
            "INVALID_INPUT"
        );
        assert!(executor.calls().is_empty());
    }

    const GENERATIONS_JSON: &str = r#"[
        {
            "generation": 2,
            "date": "2025-02-01 09:00:00",
            "nixosVersion": "25.05.20250201.abc",
            "kernelVersion": "6.12.0",
            "configurationRevision": "Unknown",
            "specialisations": [],
            "current": true
        },
        {
            "generation": 1,
            "date": "2025-01-01 09:00:00",
            "nixosVersion": "25.05.20250101.def",
            "kernelVersion": "6.12.0",
            "configurationRevision": "Unknown",
            "specialisations": [],
            "current": false
        }
    ]"#;

    #[test]
    fn lists_generations_from_nixos_rebuild_and_marks_the_current_one() {
        let host = nixos_host().command("nixos-rebuild", GENERATIONS_JSON, "", 0);
        let ops =
            NixosOperations::with_executor(Arc::new(host), MockExecutor::succeeding());

        let generations = ops.list_generations().expect("generation list");

        assert_eq!(generations.len(), 2);
        assert_eq!(generations[0].id, 1, "sorted by generation number");
        assert!(!generations[0].current);
        assert_eq!(generations[1].id, 2);
        assert!(generations[1].current);
        assert_eq!(
            generations[1].label,
            "2025-02-01 09:00:00 · NixOS 25.05.20250201.abc · kernel 6.12.0"
        );
    }

    #[test]
    fn lists_no_generations_without_a_system_profile() {
        let host = FixtureHost::new("/home/fixture");
        let ops =
            NixosOperations::with_executor(Arc::new(host), MockExecutor::succeeding());

        assert!(ops.list_generations().expect("empty list").is_empty());
    }

    #[test]
    fn reports_listing_failures_with_the_command_and_stderr() {
        let host = nixos_host().command(
            "nixos-rebuild",
            "",
            "error: unrecognised flag 'list-generations'\n",
            1,
        );
        let ops =
            NixosOperations::with_executor(Arc::new(host), MockExecutor::succeeding());

        let err = ops.list_generations().expect_err("listing failed");
        let message = err.to_string();
        assert!(message.contains("nixos-rebuild list-generations --json"));
        assert!(message.contains("error: unrecognised flag 'list-generations'"));
        assert!(message.contains("exit code 1"));
    }

    #[test]
    fn rejects_unparsable_generation_output_instead_of_guessing() {
        let err = parse_generations("Generation  Build-date\n19  2026-12-03\n")
            .expect_err("table output is not JSON");
        assert!(err
            .to_string()
            .contains("could not parse `nixos-rebuild list-generations --json`"));
    }

    #[test]
    fn tolerates_missing_optional_generation_fields() {
        let parsed = parse_generations(
            "[{\"generation\":3,\"date\":\"2025-03-03 03:03:03\",\"current\":false}]",
        )
        .expect("optional fields are optional");

        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, 3);
        assert_eq!(parsed[0].label, "2025-03-03 03:03:03");
        assert!(!parsed[0].current, "no current flag means not current");
    }
}
