use std::path::Path;

use async_trait::async_trait;

use crate::models::{
    AppError, CommandPreview, ConfigRoot, DesktopCapabilities, DesktopInfo, DesktopState,
    DistroAction, DistroCapabilities, DistroInfo, GenerationInfo, ValidationReport,
};

/// Integration boundary for Linux distribution-specific behavior.
#[async_trait]
pub trait DistroIntegration: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn capabilities(&self) -> DistroCapabilities;

    async fn detect(&self) -> Result<Option<DistroInfo>, AppError>;
    async fn discover_configs(&self) -> Result<Vec<ConfigRoot>, AppError>;
    async fn prepare_action(&self, action: DistroAction) -> Result<CommandPreview, AppError>;
    async fn list_generations(&self) -> Result<Vec<GenerationInfo>, AppError>;
}

/// Integration boundary for desktop environment / window manager behavior.
#[async_trait]
pub trait DesktopIntegration: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn capabilities(&self) -> DesktopCapabilities;

    async fn detect(&self) -> Result<Option<DesktopInfo>, AppError>;
    async fn discover_configs(&self) -> Result<Vec<ConfigRoot>, AppError>;
    async fn query_state(&self) -> Result<DesktopState, AppError>;
    async fn prepare_reload(&self) -> Result<CommandPreview, AppError>;
}

/// File-format configuration validator interface.
#[async_trait]
pub trait ConfigValidator: Send + Sync {
    fn id(&self) -> &'static str;

    /// Short, plain-language name shown next to diagnostics in the UI.
    fn display_name(&self) -> &'static str {
        self.id()
    }

    fn supports(&self, path: &Path) -> bool;
    async fn validate(&self, path: &Path, content: &str) -> Result<ValidationReport, AppError>;
}
