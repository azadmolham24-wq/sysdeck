pub mod models;
pub mod registry;
pub mod traits;

pub use models::*;
pub use registry::IntegrationRegistry;
pub use traits::{ConfigValidator, DesktopIntegration, DistroIntegration};
