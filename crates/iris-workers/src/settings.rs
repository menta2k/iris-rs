//! The global settings as the workers see them (spec 009 D8), and what they make
//! of a delivery failure.

use std::sync::Arc;
use std::time::Duration;

use iris_core::bounce_rule::{decide, Verdict};
use iris_core::entity::GlobalSettings;
use iris_core::{
    BounceRule, BounceRuleRepository, DomainResult, GlobalSettingsRepository, IngestEffect,
    NewSuppression,
};
use tokio::sync::Mutex;
use tokio::time::Instant;

/// How old the settings in use may be. Every node must follow a change within
/// 10 seconds (FR-010).
const MAX_AGE: Duration = Duration::from_secs(5);

/// What decides about the recipients of failed messages.
#[derive(Debug, Clone)]
pub(crate) struct LiveSettings {
    pub settings: Arc<GlobalSettings>,
    pub rules: Arc<Vec<BounceRule>>,
}

struct Cached {
    live: LiveSettings,
    checked_at: Instant,
}

/// Reads the settings when they are needed, at most every few seconds. While
/// they cannot be read, the last known ones stay in use.
pub struct SettingsProvider {
    store: Arc<dyn GlobalSettingsRepository>,
    rules: Option<Arc<dyn BounceRuleRepository>>,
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
            rules: None,
            cached: Mutex::new(None),
        }
    }

    /// Also use the operator's own bounce rules. Without, there are none.
    #[must_use]
    pub fn with_rules(self, rules: Arc<dyn BounceRuleRepository>) -> Self {
        Self {
            rules: Some(rules),
            ..self
        }
    }

    /// The settings to use now.
    ///
    /// # Errors
    /// The storage error if they were never read successfully. There is no
    /// default to fall back on: guessing could suppress addresses that the
    /// administrator wants left alone.
    pub async fn current(&self) -> DomainResult<Arc<GlobalSettings>> {
        Ok(self.live().await?.settings)
    }

    /// The settings and bounce rules to use now.
    ///
    /// # Errors
    /// As [`Self::current`].
    pub(crate) async fn live(&self) -> DomainResult<LiveSettings> {
        let mut cached = self.cached.lock().await;
        if let Some(c) = cached.as_ref() {
            if c.checked_at.elapsed() < MAX_AGE {
                return Ok(c.live.clone());
            }
        }
        let live = match (self.read().await, cached.as_ref()) {
            (Ok(new), _) => new,
            (Err(e), Some(old)) => {
                tracing::warn!("global settings not readable, using the last known ones: {e}");
                old.live.clone()
            }
            (Err(e), None) => return Err(e),
        };
        *cached = Some(Cached {
            live: live.clone(),
            checked_at: Instant::now(),
        });
        Ok(live)
    }

    async fn read(&self) -> DomainResult<LiveSettings> {
        let rules = match &self.rules {
            Some(rules) => rules.list().await?,
            None => vec![],
        };
        Ok(LiveSettings {
            settings: Arc::new(self.store.get().await?),
            rules: Arc::new(rules),
        })
    }
}

/// Lifetime of an automatic suppression; `None` never expires.
pub(crate) fn suppression_ttl(settings: &GlobalSettings) -> Option<u64> {
    u64::try_from(settings.suppression_ttl_secs)
        .ok()
        .filter(|&secs| secs > 0)
}

/// A message that finally failed.
pub(crate) struct Failure<'a> {
    pub address: String,
    /// What the server answered.
    pub response: &'a str,
    /// It waited too long.
    pub expired: bool,
    /// Recorded if Iris itself decides that the address is bad.
    pub hard_reason: String,
    pub source: &'a str,
}

/// What a final delivery failure means for its recipient (FR-018, spec 018 FR-006).
pub(crate) fn failure_effect(live: &LiveSettings, failure: Failure<'_>) -> IngestEffect {
    let decision = decide(
        &live.rules,
        &live.settings,
        failure.response,
        failure.expired,
    );
    let suppression = |own_reason: String, ttl_secs| NewSuppression {
        address: failure.address,
        mailclass: String::new(),
        reason: decision
            .rule
            .map_or(own_reason, |r| format!("rule: {}", r.settings.pattern)),
        source: failure.source.to_string(),
        ttl_secs,
    };
    match (decision.verdict, decision.rule) {
        (Verdict::SuppressAfter { failures, ttl_secs }, Some(rule)) => IngestEffect::RuleBounce {
            rule_id: rule.id,
            threshold: failures,
            suppression: suppression(String::new(), ttl_secs),
        },
        (Verdict::Suppress { ttl_secs }, _) => {
            IngestEffect::Suppress(suppression(failure.hard_reason, ttl_secs))
        }
        (Verdict::Count { failures, ttl_secs }, _) => IngestEffect::SoftBounce {
            threshold: failures,
            suppression: NewSuppression {
                // Other failures may have been counted as well.
                reason: "soft-bounces".into(),
                ..suppression(String::new(), ttl_secs)
            },
        },
        (Verdict::Nothing | Verdict::SuppressAfter { .. }, _) => IngestEffect::None,
    }
}
