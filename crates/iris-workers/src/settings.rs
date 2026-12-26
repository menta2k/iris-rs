//! The global settings as the workers see them (spec 009 D8), and what they make
//! of a delivery failure.

use std::sync::Arc;
use std::time::Duration;

use iris_core::entity::GlobalSettings;
use iris_core::{
    BounceFault, DomainResult, GlobalSettingsRepository, IngestEffect, NewSuppression,
};
use tokio::sync::Mutex;
use tokio::time::Instant;

/// How old the settings in use may be. Every node must follow a change within
/// 10 seconds (FR-010).
const MAX_AGE: Duration = Duration::from_secs(5);

struct Cached {
    settings: Arc<GlobalSettings>,
    checked_at: Instant,
}

/// Reads the settings when they are needed, at most every few seconds. While
/// they cannot be read, the last known ones stay in use.
pub struct SettingsProvider {
    store: Arc<dyn GlobalSettingsRepository>,
    cached: Mutex<Option<Cached>>,
}

impl std::fmt::Debug for SettingsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsProvider").finish_non_exhaustive()
    }
}

impl SettingsProvider {
    #[must_use]
    pub fn new(store: Arc<dyn GlobalSettingsRepository>) -> Self {
        Self {
            store,
            cached: Mutex::new(None),
        }
    }

    /// The settings to use now.
    ///
    /// # Errors
    /// The storage error if they were never read successfully. There is no
    /// default to fall back on: guessing could suppress addresses that the
    /// administrator wants left alone.
    pub async fn current(&self) -> DomainResult<Arc<GlobalSettings>> {
        let mut cached = self.cached.lock().await;
        if let Some(c) = cached.as_ref() {
            if c.checked_at.elapsed() < MAX_AGE {
                return Ok(c.settings.clone());
            }
        }
        let settings = match (self.store.get().await, cached.as_ref()) {
            (Ok(new), _) => Arc::new(new),
            (Err(e), Some(old)) => {
                tracing::warn!("global settings not readable, using the last known ones: {e}");
                old.settings.clone()
            }
            (Err(e), None) => return Err(e),
        };
        *cached = Some(Cached {
            settings: settings.clone(),
            checked_at: Instant::now(),
        });
        Ok(settings)
    }
}

/// Lifetime of an automatic suppression; `None` never expires.
pub(crate) fn suppression_ttl(settings: &GlobalSettings) -> Option<u64> {
    u64::try_from(settings.suppression_ttl_secs)
        .ok()
        .filter(|&secs| secs > 0)
}

/// What a final delivery failure means for its recipient (FR-018).
pub(crate) fn failure_effect(
    settings: &GlobalSettings,
    fault: BounceFault,
    address: String,
    hard_reason: String,
    source: &str,
) -> IngestEffect {
    let suppression = |reason: String| NewSuppression {
        address,
        mailclass: String::new(),
        reason,
        source: source.to_string(),
        ttl_secs: suppression_ttl(settings),
    };
    match fault {
        BounceFault::Recipient if settings.auto_suppress_hard_bounces => {
            IngestEffect::Suppress(suppression(hard_reason))
        }
        BounceFault::Unclear => match u32::try_from(settings.soft_bounce_threshold) {
            Ok(threshold) if threshold > 0 => IngestEffect::SoftBounce {
                threshold,
                suppression: suppression("soft-bounces".to_string()),
            },
            _ => IngestEffect::None,
        },
        BounceFault::Recipient | BounceFault::Sender => IngestEffect::None,
    }
}
