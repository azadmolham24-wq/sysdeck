//! Fixture [`HyprlandHost`] used by tests.
//!
//! No test touches the real filesystem or spawns a process: directories, files,
//! environment variables, and command output are all declared up front.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use app_core::AppError;

use crate::host::{CommandOutput, HyprlandHost};

#[derive(Debug, Clone, Default)]
pub struct FixtureResponse {
    pub stdout: String,
    pub stderr: String,
    pub status: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRun {
    pub program: String,
    pub args: Vec<String>,
}

/// Declarative host used by the Hyprland integration tests.
#[derive(Debug, Default)]
pub struct FixtureHyprlandHost {
    dirs: HashSet<PathBuf>,
    files: HashMap<PathBuf, String>,
    home: Option<PathBuf>,
    config_home: Option<PathBuf>,
    env: HashMap<String, String>,
    responses: HashMap<String, FixtureResponse>,
    runs: Mutex<Vec<RecordedRun>>,
}

impl FixtureHyprlandHost {
    /// Creates a host with `$HOME = home` and `$XDG_CONFIG_HOME = home/.config`.
    pub fn new(home: &str) -> Self {
        let home = PathBuf::from(home);
        Self {
            config_home: Some(home.join(".config")),
            home: Some(home),
            ..Self::default()
        }
    }

    pub fn with_config_home(mut self, path: &str) -> Self {
        self.config_home = Some(PathBuf::from(path));
        self
    }

    pub fn dir(mut self, path: &str) -> Self {
        self.dirs.insert(PathBuf::from(path));
        self
    }

    pub fn file(mut self, path: &str, content: &str) -> Self {
        self.files.insert(PathBuf::from(path), content.to_string());
        self
    }

    pub fn env(mut self, key: &str, value: &str) -> Self {
        self.env.insert(key.to_string(), value.to_string());
        self
    }

    pub fn command(mut self, program: &str, stdout: &str, stderr: &str, status: i32) -> Self {
        self.responses.insert(
            program.to_string(),
            FixtureResponse {
                stdout: stdout.to_string(),
                stderr: stderr.to_string(),
                status,
            },
        );
        self
    }

    pub fn runs(&self) -> Vec<RecordedRun> {
        self.runs.lock().expect("runs lock").clone()
    }
}

impl HyprlandHost for FixtureHyprlandHost {
    fn exists(&self, path: &Path) -> bool {
        self.files.contains_key(path) || self.dirs.contains(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.contains(path)
    }

    fn read_to_string(&self, path: &Path) -> Result<String, AppError> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| AppError::NotFound(path.display().to_string()))
    }

    fn file_size(&self, path: &Path) -> Option<u64> {
        self.files.get(path).map(|content| content.len() as u64)
    }

    fn home_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn config_home(&self) -> Option<PathBuf> {
        self.config_home.clone()
    }

    fn env_var(&self, key: &str) -> Option<String> {
        self.env.get(key).cloned()
    }

    fn run(&self, program: &str, args: &[String]) -> Result<CommandOutput, AppError> {
        self.runs.lock().expect("runs lock").push(RecordedRun {
            program: program.to_string(),
            args: args.to_vec(),
        });

        let response = self
            .responses
            .get(program)
            .ok_or_else(|| AppError::Integration(format!("`{program}` is not available")))?;

        Ok(CommandOutput {
            program: program.to_string(),
            args: args.to_vec(),
            status_code: Some(response.status),
            stdout: response.stdout.clone(),
            stderr: response.stderr.clone(),
        })
    }
}
