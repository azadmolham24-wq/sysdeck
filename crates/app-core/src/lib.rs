pub mod backup;
pub mod editor;
pub mod fs;
pub mod models;
pub mod registry;
pub mod storage;
pub mod traits;

pub use backup::{BackupStore, RestoreResult, BACKUP_CONTENT_EXT, BACKUP_META_EXT};
pub use editor::{save_file, SaveFileResult};
pub use fs::{
    list_directory, read_file_for_editor, DirectoryListing, EntryKind, FileContent, FileEntry,
    LineEnding, TextEncoding, DEFAULT_DIR_ENTRY_LIMIT, MAX_READ_FILE_BYTES,
};
pub use models::*;
pub use registry::IntegrationRegistry;
pub use storage::{
    AppPaths, AppSettings, SettingsLoadResult, SettingsStatus, CURRENT_SETTINGS_VERSION,
};
pub use traits::{ConfigValidator, DesktopIntegration, DistroIntegration};
