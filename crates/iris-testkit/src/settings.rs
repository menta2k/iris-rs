//! In-memory global settings that can be changed, or made unreadable, at will.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::GlobalSettings;
use iris_core::{DomainError, DomainResult, GlobalSettingsRepository};

/// `None` means the settings cannot be read. Clones share the same state.
#[derive(Debug, Clone)]
pub struct FakeSettings {
    current: Arc<Mutex<Option<GlobalSettings>>>,
}

impl FakeSettings {
    #[must_use]
    pub fn new(settings: GlobalSettings) -> Self {
        Self {
            current: Arc::new(Mutex::new(Some(settings))),
        }
    }

    /// A store that cannot be read yet.
    #[must_use]
    pub fn unreadable() -> Self {
        Self {
            current: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set(&self, settings: Option<GlobalSettings>) {
        *self.current.lock().unwrap() = settings;
    }
}

#[async_trait]
impl GlobalSettingsRepository for FakeSettings {
    async fn get(&self) -> DomainResult<GlobalSettings> {
        let current = self.current.lock().unwrap().clone();
        current.ok_or_else(|| DomainError::dependency("settings unreachable"))
    }
    async fn update(&self, settings: GlobalSettings) -> DomainResult<GlobalSettings> {
        self.set(Some(settings.clone()));
        Ok(settings)
    }
}
