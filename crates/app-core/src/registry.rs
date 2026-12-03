use std::path::Path;
use std::sync::Arc;

use crate::traits::{ConfigValidator, DesktopIntegration, DistroIntegration};

/// Runtime registry holding registered distro, desktop, and validator implementations.
#[derive(Default)]
pub struct IntegrationRegistry {
    distros: Vec<Arc<dyn DistroIntegration>>,
    desktops: Vec<Arc<dyn DesktopIntegration>>,
    validators: Vec<Arc<dyn ConfigValidator>>,
}

impl IntegrationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_distro(&mut self, distro: Arc<dyn DistroIntegration>) {
        self.distros.push(distro);
    }

    pub fn register_desktop(&mut self, desktop: Arc<dyn DesktopIntegration>) {
        self.desktops.push(desktop);
    }

    pub fn register_validator(&mut self, validator: Arc<dyn ConfigValidator>) {
        self.validators.push(validator);
    }

    pub fn distros(&self) -> &[Arc<dyn DistroIntegration>] {
        &self.distros
    }

    pub fn desktops(&self) -> &[Arc<dyn DesktopIntegration>] {
        &self.desktops
    }

    pub fn validators(&self) -> &[Arc<dyn ConfigValidator>] {
        &self.validators
    }

    /// Returns all registered validators that support the given file path.
    pub fn validators_for(&self, path: &Path) -> Vec<Arc<dyn ConfigValidator>> {
        self.validators
            .iter()
            .filter(|v| v.supports(path))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AppError, ValidationReport};
    use async_trait::async_trait;

    struct DummyValidator;

    #[async_trait]
    impl ConfigValidator for DummyValidator {
        fn id(&self) -> &'static str {
            "dummy-nix"
        }

        fn supports(&self, path: &Path) -> bool {
            path.extension().and_then(|s| s.to_str()) == Some("nix")
        }

        async fn validate(&self, _path: &Path, _content: &str) -> Result<ValidationReport, AppError> {
            Ok(ValidationReport {
                validator_id: self.id().to_string(),
                valid: true,
                diagnostics: Vec::new(),
            })
        }
    }

    #[test]
    fn routes_validators_by_file_path() {
        let mut registry = IntegrationRegistry::new();
        registry.register_validator(Arc::new(DummyValidator));

        assert_eq!(registry.validators_for(Path::new("flake.nix")).len(), 1);
        assert_eq!(registry.validators_for(Path::new("hyprland.conf")).len(), 0);
    }
}
