//! Fixture [`NixosHost`] used by tests.
//!
//! No test touches the real filesystem or spawns a process: directories, files,
//! and command output are all declared up front.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use app_core::AppError;

use crate::host::{CommandOutput, NixosHost};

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
    pub cwd: Option<PathBuf>,
}

/// Declarative host used by the NixOS integration tests.
#[derive(Debug, Default)]
pub struct FixtureHost {
    dirs: HashSet<PathBuf>,
    files: HashMap<PathBuf, String>,
    home: Option<PathBuf>,
    config_home: Option<PathBuf>,
    responses: HashMap<String, FixtureResponse>,
    runs: Mutex<Vec<RecordedRun>>,
    staged: Mutex<Vec<(PathBuf, String)>>,
    removed: Mutex<Vec<PathBuf>>,
}

impl FixtureHost {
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

    pub fn staged_files(&self) -> Vec<(PathBuf, String)> {
        self.staged.lock().expect("staged lock").clone()
    }

    pub fn removed_files(&self) -> Vec<PathBuf> {
        self.removed.lock().expect("removed lock").clone()
    }
}

impl NixosHost for FixtureHost {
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

    fn home_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn config_home(&self) -> Option<PathBuf> {
        self.config_home.clone()
    }

    fn stage_temp_file(&self, content: &str) -> Result<PathBuf, AppError> {
        let mut staged = self.staged.lock().expect("staged lock");
        let path = PathBuf::from(format!("/fixture-tmp/nix-{}.nix", staged.len()));
        staged.push((path.clone(), content.to_string()));
        Ok(path)
    }

    fn remove_temp_file(&self, path: &Path) {
        self.removed
            .lock()
            .expect("removed lock")
            .push(path.to_path_buf());
    }

    fn run(
        &self,
        program: &str,
        args: &[String],
        cwd: Option<&Path>,
    ) -> Result<CommandOutput, AppError> {
        self.runs.lock().expect("runs lock").push(RecordedRun {
            program: program.to_string(),
            args: args.to_vec(),
            cwd: cwd.map(Path::to_path_buf),
        });

        let response = self.responses.get(program).ok_or_else(|| {
            AppError::Integration(format!("`{program}` is not available"))
        })?;

        Ok(CommandOutput {
            program: program.to_string(),
            args: args.to_vec(),
            status_code: Some(response.status),
            stdout: response.stdout.clone(),
            stderr: response.stderr.clone(),
        })
    }
}
