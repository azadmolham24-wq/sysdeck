pub mod models;
pub mod registry;
pub mod storage;
pub mod traits;

pub use models::*;
pub use registry::IntegrationRegistry;
pub use storage::{
    AppPaths, AppSettings, SettingsLoadResult, SettingsStatus, CURRENT_SETTINGS_VERSION,
};
pub use traits::{ConfigValidator, DesktopIntegration, DistroIntegration};
