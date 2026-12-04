use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::models::AppError;

/// Application directory name under XDG base directories.
pub const APP_DIR_NAME: &str = "sysdeck";

/// Current schema version for persisted [`AppSettings`].
pub const CURRENT_SETTINGS_VERSION: u32 = 1;

/// Resolved XDG-compliant directories and file paths for SysDeck.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub settings_file: PathBuf,
    pub backups_dir: PathBuf,
    pub logs_dir: PathBuf,
}

impl AppPaths {
    /// Builds [`AppPaths`] from explicit XDG base directories (`XDG_CONFIG_HOME`,
    /// `XDG_DATA_HOME`, `XDG_STATE_HOME`).
    pub fn from_xdg_bases(
        config_home: impl Into<PathBuf>,
        data_home: impl Into<PathBuf>,
        state_home: impl Into<PathBuf>,
    ) -> Self {
        let config_dir = config_home.into().join(APP_DIR_NAME);
        let data_dir = data_home.into().join(APP_DIR_NAME);
        let state_dir = state_home.into().join(APP_DIR_NAME);

        Self {
            settings_file: config_dir.join("settings.json"),
            backups_dir: data_dir.join("backups"),
            logs_dir: state_dir.join("logs"),
            config_dir,
            data_dir,
            state_dir,
        }
    }

    /// Resolves XDG base directories from environment variables with standard
    /// `$HOME/.config`, `$HOME/.local/share`, and `$HOME/.local/state` fallbacks.
    pub fn from_env() -> Result<Self, AppError> {
        let home = std::env::var_os("HOME").map(PathBuf::from);

        let resolve = |var: &str, fallback_suffix: &str| -> Result<PathBuf, AppError> {
            if let Some(val) = std::env::var_os(var).filter(|v| !v.is_empty()) {
                return Ok(PathBuf::from(val));
            }
            home.as_ref()
                .map(|h| h.join(fallback_suffix))
                .ok_or_else(|| {
                    AppError::Integration(format!(
                        "cannot resolve {var}: neither {var} nor HOME is set"
                    ))
                })
        };

        let config_home = resolve("XDG_CONFIG_HOME", ".config")?;
        let data_home = resolve("XDG_DATA_HOME", ".local/share")?;
        let state_home = resolve("XDG_STATE_HOME", ".local/state")?;

        Ok(Self::from_xdg_bases(config_home, data_home, state_home))
    }

    /// Ensures all application config, data, backup, state, and log directories exist.
    pub fn ensure_dirs(&self) -> Result<(), AppError> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.backups_dir,
            &self.state_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// Loads settings from `settings_file`, falling back to defaults on missing,
    /// corrupt, or incompatible files without crashing.
    pub fn load_settings(&self) -> SettingsLoadResult {
        load_settings_from_path(&self.settings_file)
    }

    /// Atomically writes `settings` to `settings_file` (write temp file, sync, rename).
    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), AppError> {
        save_settings_atomic(&self.settings_file, settings)
    }
}

/// Typed, versioned application settings persisted in `settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub version: u32,
    pub theme: String,
    pub confirm_before_apply: bool,
    pub backup_on_save: bool,
    pub preferred_shell: Option<String>,
    pub recent_roots: Vec<PathBuf>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: CURRENT_SETTINGS_VERSION,
            theme: "dark".to_string(),
            confirm_before_apply: true,
            backup_on_save: true,
            preferred_shell: None,
            recent_roots: Vec::new(),
        }
    }
}

/// Outcome of loading [`AppSettings`] from disk.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SettingsStatus {
    Loaded,
    MissingFallback,
    CorruptFallback,
    Migrated,
    FutureVersionFallback,
}

/// Loaded settings along with status and an optional user-facing notice.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsLoadResult {
    pub settings: AppSettings,
    pub status: SettingsStatus,
    pub notice: Option<String>,
}

fn load_settings_from_path(path: &Path) -> SettingsLoadResult {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return SettingsLoadResult {
                settings: AppSettings::default(),
                status: SettingsStatus::MissingFallback,
                notice: Some(format!(
                    "Settings file not found at {}; using default settings.",
                    path.display()
                )),
            };
        }
        Err(err) => {
            return SettingsLoadResult {
                settings: AppSettings::default(),
                status: SettingsStatus::CorruptFallback,
                notice: Some(format!(
                    "Failed to read settings file at {} ({err}); using default settings.",
                    path.display()
                )),
            };
        }
    };

    let value: serde_json::Value = match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(val) if val.is_object() => val,
        Ok(_) => {
            return SettingsLoadResult {
                settings: AppSettings::default(),
                status: SettingsStatus::CorruptFallback,
                notice: Some(format!(
                    "Settings file at {} is corrupt (expected JSON object); using default settings.",
                    path.display()
                )),
            };
        }
        Err(err) => {
            return SettingsLoadResult {
                settings: AppSettings::default(),
                status: SettingsStatus::CorruptFallback,
                notice: Some(format!(
                    "Settings file at {} is corrupt ({err}); using default settings.",
                    path.display()
                )),
            };
        }
    };

    let file_version = match value.get("version") {
        Some(v) => match v.as_u64() {
            Some(n) => u32::try_from(n).unwrap_or(u32::MAX),
            None => {
                return SettingsLoadResult {
                    settings: AppSettings::default(),
                    status: SettingsStatus::CorruptFallback,
                    notice: Some(format!(
                        "Settings file at {} has invalid version field; using default settings.",
                        path.display()
                    )),
                };
            }
        },
        None => 0,
    };

    if file_version > CURRENT_SETTINGS_VERSION {
        return SettingsLoadResult {
            settings: AppSettings::default(),
            status: SettingsStatus::FutureVersionFallback,
            notice: Some(format!(
                "Settings file version v{file_version} is newer than supported v{CURRENT_SETTINGS_VERSION}; using default settings."
            )),
        };
    }

    let mut settings: AppSettings = match serde_json::from_value(value) {
        Ok(parsed) => parsed,
        Err(err) => {
            return SettingsLoadResult {
                settings: AppSettings::default(),
                status: SettingsStatus::CorruptFallback,
                notice: Some(format!(
                    "Settings file at {} is corrupt ({err}); using default settings.",
                    path.display()
                )),
            };
        }
    };

    if file_version < CURRENT_SETTINGS_VERSION {
        settings.version = CURRENT_SETTINGS_VERSION;
        return SettingsLoadResult {
            settings,
            status: SettingsStatus::Migrated,
            notice: Some(format!(
                "Migrated settings from v{file_version} to v{CURRENT_SETTINGS_VERSION}."
            )),
        };
    }

    SettingsLoadResult {
        settings,
        status: SettingsStatus::Loaded,
        notice: None,
    }
}

fn save_settings_atomic(path: &Path, settings: &AppSettings) -> Result<(), AppError> {
    let parent = path.parent().ok_or_else(|| {
        AppError::InvalidInput(format!("settings path has no parent: {}", path.display()))
    })?;
    fs::create_dir_all(parent)?;

    let mut to_write = settings.clone();
    to_write.version = CURRENT_SETTINGS_VERSION;

    let json = serde_json::to_string_pretty(&to_write)
        .map_err(|e| AppError::Integration(format!("failed to serialize settings: {e}")))?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_name = format!(".settings.json.tmp.{}.{nanos}", std::process::id());
    let tmp_path = parent.join(tmp_name);

    let write_result = (|| -> Result<(), AppError> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sysdeck-storage-{name}-{nanos}"));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn xdg_bases_define_config_data_state_backups_and_logs() {
        let root = temp_root("paths");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );

        assert_eq!(paths.config_dir, root.join("cfg/sysdeck"));
        assert_eq!(paths.settings_file, root.join("cfg/sysdeck/settings.json"));
        assert_eq!(paths.data_dir, root.join("data/sysdeck"));
        assert_eq!(paths.backups_dir, root.join("data/sysdeck/backups"));
        assert_eq!(paths.state_dir, root.join("state/sysdeck"));
        assert_eq!(paths.logs_dir, root.join("state/sysdeck/logs"));

        paths.ensure_dirs().expect("ensure_dirs should succeed");
        assert!(paths.config_dir.is_dir());
        assert!(paths.backups_dir.is_dir());
        assert!(paths.logs_dir.is_dir());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_missing_settings_falls_back_to_defaults_with_notice() {
        let root = temp_root("missing");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );

        let result = paths.load_settings();
        assert_eq!(result.status, SettingsStatus::MissingFallback);
        assert_eq!(result.settings, AppSettings::default());
        assert!(result
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("not found")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_corrupt_settings_falls_back_without_overwriting_file() {
        let root = temp_root("corrupt");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );
        paths.ensure_dirs().expect("ensure_dirs");
        fs::write(&paths.settings_file, "{ not valid json !!!").expect("write corrupt");

        let result = paths.load_settings();
        assert_eq!(result.status, SettingsStatus::CorruptFallback);
        assert_eq!(result.settings, AppSettings::default());
        assert!(result
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("corrupt")));

        // Corrupt file is preserved untouched for user inspection.
        let raw = fs::read_to_string(&paths.settings_file).expect("read raw");
        assert_eq!(raw, "{ not valid json !!!");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_old_version_settings_migrates_to_current_version() {
        let root = temp_root("old-version");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );
        paths.ensure_dirs().expect("ensure_dirs");
        fs::write(
            &paths.settings_file,
            r#"{ "version": 0, "theme": "light", "confirmBeforeApply": false }"#,
        )
        .expect("write v0 settings");

        let result = paths.load_settings();
        assert_eq!(result.status, SettingsStatus::Migrated);
        assert_eq!(result.settings.version, CURRENT_SETTINGS_VERSION);
        assert_eq!(result.settings.theme, "light");
        assert!(!result.settings.confirm_before_apply);
        assert!(result.settings.backup_on_save);
        assert!(result
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("Migrated settings from v0")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_settings_writes_atomically_and_roundtrips() {
        let root = temp_root("atomic-save");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );

        let custom = AppSettings {
            theme: "nord".to_string(),
            preferred_shell: Some("/bin/zsh".to_string()),
            recent_roots: vec![PathBuf::from("/etc/nixos")],
            ..AppSettings::default()
        };

        paths.save_settings(&custom).expect("save should succeed");
        let loaded = paths.load_settings();
        assert_eq!(loaded.status, SettingsStatus::Loaded);
        assert_eq!(loaded.notice, None);
        assert_eq!(loaded.settings, custom);

        // No leftover temp files in config_dir.
        let entries: Vec<_> = fs::read_dir(&paths.config_dir)
            .expect("read config dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["settings.json"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_future_version_settings_falls_back_without_overwriting() {
        let root = temp_root("future");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );
        paths.ensure_dirs().expect("ensure_dirs");
        let raw = r#"{ "version": 99, "theme": "from-the-future" }"#;
        fs::write(&paths.settings_file, raw).expect("write future settings");

        let result = paths.load_settings();

        assert_eq!(result.status, SettingsStatus::FutureVersionFallback);
        assert_eq!(result.settings, AppSettings::default());
        assert!(result
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("newer than supported")));
        assert_eq!(
            fs::read_to_string(&paths.settings_file).expect("read raw"),
            raw,
            "a newer file must never be rewritten by an older app"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_settings_with_an_invalid_version_field_falls_back() {
        let root = temp_root("bad-version");
        let paths = AppPaths::from_xdg_bases(
            root.join("cfg"),
            root.join("data"),
            root.join("state"),
        );
        paths.ensure_dirs().expect("ensure_dirs");
        fs::write(&paths.settings_file, r#"{ "version": "one" }"#)
            .expect("write invalid version");

        let result = paths.load_settings();

        assert_eq!(result.status, SettingsStatus::CorruptFallback);
        assert_eq!(result.settings, AppSettings::default());
        assert!(result
            .notice
            .as_deref()
            .is_some_and(|n| n.contains("invalid version")));

        let _ = fs::remove_dir_all(&root);
    }
}
