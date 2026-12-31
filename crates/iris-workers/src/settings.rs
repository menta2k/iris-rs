//! The global settings as the workers see them (spec 009 D8), and what they make
//! of a delivery failure.

use std::sync::Arc;
use std::time::Duration;

use iris_core::bounce_rule::{Decision, Verdict};
use iris_core::cause::{is_own_ending, proves_missing_domain, Cause};
use iris_core::cause_policy::{judge, CauseCount, CausePolicy, CausePolicyRepository, Failed};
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
    /// The policy per cause (spec 037). Empty: everything is judged as before.
    pub policies: Arc<Vec<CausePolicy>>,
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
    causes: Option<Arc<dyn CausePolicyRepository>>,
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
            causes: None,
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

    /// Also use the policy per cause of failed deliveries. Without, there are none.
    #[must_use]
    pub fn with_causes(self, causes: Arc<dyn CausePolicyRepository>) -> Self {
        Self {
            causes: Some(causes),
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
        let policies = match &self.causes {
            Some(causes) => causes.list().await?,
            None => vec![],
        };
        Ok(LiveSettings {
            settings: Arc::new(self.store.get().await?),
            rules: Arc::new(rules),
            policies: Arc::new(policies),
        })
    }
}

/// Lifetime of an automatic suppression; `None` never expires.
pub(crate) fn suppression_ttl(settings: &GlobalSettings) -> Option<u64> {
    u64::try_from(settings.suppression_ttl_secs)
        .ok()
        .filter(|&secs| secs > 0)
}

/// A delivery that failed.
pub(crate) struct Failure<'a> {
    pub address: String,
    /// What the server answered.
    pub response: &'a str,
    pub failed: Failed,
    /// Recorded if Iris itself decides that the address is bad.
    pub hard_reason: String,
    pub source: &'a str,
    /// KumoMTA itself reports this, with no other server involved.
    pub own: bool,
}

/// The cause of a failure and what it means for its recipient (spec 037): the policy of
/// the cause counts it; where none does, a final failure is judged as before (spec 009
/// FR-018, spec 018 FR-006) and an attempt has no consequence.
pub(crate) fn failure_effect(live: &LiveSettings, failure: Failure<'_>) -> (Cause, IngestEffect) {
    if is_own_ending(failure.response) {
        return (Cause::Unknown, IngestEffect::None);
    }
    let judgement = judge(
        &live.rules,
        &live.policies,
        &live.settings,
        failure.response,
        failure.failed,
    );
    let legacy = judgement
        .legacy
        .as_ref()
        .map_or(IngestEffect::None, |decision| {
            legacy_effect(decision, &failure)
        });
    let effect = match judgement.policy {
        Some(policy) => IngestEffect::Cause {
            count: CauseCount::new(policy, target(judgement.cause, &failure), failure.source),
            legacy: Box::new(legacy),
        },
        None => legacy,
    };
    (judgement.cause, effect)
}

/// What is suppressed: the whole domain if our own lookup found it missing, else the
/// address.
fn target(cause: Cause, failure: &Failure<'_>) -> String {
    let domain = failure.address.rsplit_once('@').map(|(_, domain)| domain);
    match domain {
        Some(domain)
            if failure.own
                && cause == Cause::DomainMissing
                && proves_missing_domain(failure.response, domain) =>
        {
            format!("@{}", domain.to_lowercase())
        }
        _ => failure.address.clone(),
    }
}

/// What the judgement of before means for the recipient of a final failure.
fn legacy_effect(decision: &Decision<'_>, failure: &Failure<'_>) -> IngestEffect {
    let suppression = |own_reason: String, ttl_secs| NewSuppression {
        address: failure.address.clone(),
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
            IngestEffect::Suppress(suppression(failure.hard_reason.clone(), ttl_secs))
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
