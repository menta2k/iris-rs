//! Alert rules, and when an incident starts and ends (spec 015).

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{DomainError, DomainResult};

/// A condition must be over for at least so long before an incident ends.
pub const MIN_RECOVERY_SECS: i64 = 120;
/// More incidents of one rule at a time say nothing new.
pub const MAX_INCIDENTS_PER_RULE: usize = 20;
/// Rates of fewer messages than this never alert, unless the rule says otherwise.
pub const DEFAULT_MIN_MESSAGES: i64 = 100;
pub const MAX_SILENCE_DAYS: i64 = 30;
pub const MAX_NOTE_CHARS: usize = 1_000;
pub const INCIDENTS_KEPT_DAYS: i32 = 400;
const MAX_NAME_CHARS: usize = 100;
const MAX_CHANNELS: usize = 20;
const MAX_FILTER_CHARS: usize = 255;

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $text)] $variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == text)
            }
        }
    };
}

text_enum!(AlertKind {
    WorkerStalled = "worker_stalled",
    NodeSilent = "node_silent",
    ConfigNotTaken = "config_not_taken",
    DeploymentStopped = "deployment_stopped",
    QueueSize = "queue_size",
    QueueAge = "queue_age",
    BounceRate = "bounce_rate",
    DeferralRate = "deferral_rate",
    ComplaintRate = "complaint_rate",
    CertificateExpiry = "certificate_expiry",
    DomainFailing = "domain_failing",
    IpListed = "ip_listed",
    SuppressionsRising = "suppressions_rising",
    WarmupPaused = "warmup_paused",
    ProxyRouteFailing = "proxy_route_failing",
    DatabaseMoved = "database_moved",
});

text_enum!(Severity {
    Info = "info",
    Warning = "warning",
    Critical = "critical",
});

text_enum!(IncidentState {
    Pending = "pending",
    Open = "open",
    Resolved = "resolved",
});

text_enum!(
    /// What the subjects of a rate are.
    RateBy {
        Provider = "provider",
        Source = "source",
    }
);

/// The number that a rule compares with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LimitInfo {
    pub label: &'static str,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct KindInfo {
    pub kind: AlertKind,
    pub title: &'static str,
    pub description: &'static str,
    pub limit: Option<LimitInfo>,
    /// Whether `by`, `provider`, `source` and `min_messages` apply.
    pub rate: bool,
    /// Whether `days` applies.
    pub days: bool,
}

const fn limit(label: &'static str, min: f64, max: f64, default: f64) -> Option<LimitInfo> {
    Some(LimitInfo {
        label,
        min,
        max,
        default,
    })
}

impl AlertKind {
    #[must_use]
    pub fn info(self) -> KindInfo {
        let (title, description, limit, rate, days) = match self {
            Self::WorkerStalled => (
                "Worker stalled",
                "A background worker of a node that reports has stopped working.",
                None,
                false,
                false,
            ),
            Self::NodeSilent => (
                "Node not seen",
                "Iris on a node of the cluster does not report, or its KumoMTA does not answer.",
                None,
                false,
                false,
            ),
            Self::ConfigNotTaken => (
                "Configuration not taken",
                "A node still runs another configuration than the published one, although no \
                 deployment is going on.",
                None,
                false,
                false,
            ),
            Self::DeploymentStopped => (
                "Deployment stopped",
                "A deployment has stopped and waits for a decision.",
                None,
                false,
                false,
            ),
            Self::QueueSize => (
                "Queue too large",
                "More messages wait in one queue, on all nodes together.",
                limit("Messages", 1.0, 1e9, 10_000.0),
                false,
                false,
            ),
            Self::QueueAge => (
                "Queue too old",
                "The oldest message of a queue has waited longer.",
                limit("Hours", 0.1, 8_760.0, 24.0),
                false,
                false,
            ),
            Self::BounceRate => (
                "Bounce rate",
                "Refused and expired messages of the last one to two hours.",
                limit("Percent", 0.01, 100.0, 10.0),
                true,
                false,
            ),
            Self::DeferralRate => (
                "Deferral rate",
                "Attempts of the last one to two hours that were put off.",
                limit("Percent", 0.01, 100.0, 50.0),
                true,
                false,
            ),
            Self::ComplaintRate => (
                "Complaint rate",
                "Complaints of the last 24 hours, for delivered messages.",
                limit("Percent", 0.01, 100.0, 0.1),
                true,
                false,
            ),
            Self::CertificateExpiry => (
                "Certificate close to expiry",
                "A certificate that Iris obtains was not renewed in time.",
                None,
                false,
                true,
            ),
            Self::DomainFailing => (
                "Domain failing",
                "A check of Domain Health fails for a sending domain.",
                None,
                false,
                false,
            ),
            Self::IpListed => (
                "Sending IP on a blocklist",
                "One of the configured blocklists has the address of a VMTA.",
                None,
                false,
                false,
            ),
            Self::SuppressionsRising => (
                "Suppressions rising",
                "Mail results suppressed at least 50 addresses in the last hour, and so many \
                 times the hourly average of the last 7 days.",
                limit("Times the average", 1.0, 1_000.0, 5.0),
                false,
                false,
            ),
            Self::WarmupPaused => (
                "Warm-up paused",
                "Iris paused the warm-up of a sending IP because of a blocklist, or because \
                 receivers refuse its mail.",
                None,
                false,
                false,
            ),
            Self::ProxyRouteFailing => (
                "Proxy route failing",
                "A node cannot send from an address of another node, because the proxy there is \
                 missing, does not answer, or does not have the address.",
                None,
                false,
                false,
            ),
            Self::DatabaseMoved => (
                "Database moved",
                "The database has moved to another server within the last hour, or Iris could \
                 not repair a database server.",
                None,
                false,
                false,
            ),
        };
        KindInfo {
            kind: self,
            title,
            description,
            limit,
            rate,
            days,
        }
    }
}

const DAYS_DEFAULT: i64 = 14;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<RateBy>,
    /// Only this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_messages: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<i64>,
}

fn filter(value: Option<String>, name: &str) -> DomainResult<Option<String>> {
    let value = value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    match &value {
        Some(v) if v.chars().count() > MAX_FILTER_CHARS || v.contains('\0') => {
            Err(DomainError::validation(format!("{name} is not usable")))
        }
        _ => Ok(value),
    }
}

impl Params {
    /// Complete for `kind`, with its defaults.
    ///
    /// # Errors
    /// For values that do not belong to the kind or are out of range.
    pub fn checked(self, kind: AlertKind) -> DomainResult<Self> {
        let info = kind.info();
        let invalid = |text: String| Err(DomainError::validation(text));
        let rate_only = self.by.is_some()
            || self.provider.is_some()
            || self.source.is_some()
            || self.min_messages.is_some();
        for (given, allowed, name) in [
            (self.limit.is_some(), info.limit.is_some(), "limit"),
            (rate_only, info.rate, "by, provider, source or min_messages"),
            (self.days.is_some(), info.days, "days"),
        ] {
            if given && !allowed {
                return invalid(format!("a rule of kind {} has no {name}", kind.as_str()));
            }
        }
        let limit = match info.limit {
            None => None,
            Some(l) => {
                let value = self.limit.unwrap_or(l.default);
                if !(l.min..=l.max).contains(&value) {
                    return invalid(format!("limit must be from {} to {}", l.min, l.max));
                }
                Some(value)
            }
        };
        let days = info.days.then(|| self.days.unwrap_or(DAYS_DEFAULT));
        if days.is_some_and(|d| !(1..=365).contains(&d)) {
            return invalid("days must be from 1 to 365".into());
        }
        let min_messages = info
            .rate
            .then(|| self.min_messages.unwrap_or(DEFAULT_MIN_MESSAGES));
        if min_messages.is_some_and(|m| !(1..=1_000_000_000).contains(&m)) {
            return invalid("min_messages must be from 1 to 1000000000".into());
        }
        Ok(Self {
            limit,
            days,
            min_messages,
            by: info.rate.then(|| self.by.unwrap_or(RateBy::Provider)),
            provider: filter(self.provider, "provider")?,
            source: filter(self.source, "source")?,
        })
    }
}

/// What an operator decides about a rule.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlertRuleSettings {
    pub name: String,
    pub kind: AlertKind,
    pub params: Params,
    pub severity: Severity,
    /// How long the condition must last.
    pub for_secs: i32,
    /// How often to remind of an incident that nobody has acknowledged.
    pub repeat_secs: Option<i32>,
    pub channels: Vec<Uuid>,
    pub enabled: bool,
}

impl AlertRuleSettings {
    /// # Errors
    /// Says what is not allowed.
    pub fn checked(self) -> DomainResult<Self> {
        let name = self.name.trim().to_string();
        if name.is_empty()
            || name.chars().count() > MAX_NAME_CHARS
            || name.chars().any(char::is_control)
        {
            return Err(DomainError::validation(
                "name must have 1 to 100 characters on one line",
            ));
        }
        if !(0..=86_400).contains(&self.for_secs) {
            return Err(DomainError::validation("for_secs must be from 0 to 86400"));
        }
        if self
            .repeat_secs
            .is_some_and(|r| !(900..=604_800).contains(&r))
        {
            return Err(DomainError::validation(
                "repeat_secs must be from 900 to 604800",
            ));
        }
        let mut seen = HashSet::new();
        let channels: Vec<Uuid> = self
            .channels
            .into_iter()
            .filter(|c| seen.insert(*c))
            .collect();
        if channels.len() > MAX_CHANNELS {
            return Err(DomainError::validation("a rule has at most 20 channels"));
        }
        Ok(Self {
            name,
            params: self.params.checked(self.kind)?,
            channels,
            ..self
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlertRule {
    pub id: Uuid,
    #[serde(flatten)]
    pub settings: AlertRuleSettings,
}

/// Something for which a condition holds now.
#[derive(Debug, Clone, PartialEq)]
pub struct Bad {
    /// The node, queue, domain or similar.
    pub subject: String,
    pub value: Option<f64>,
    pub text: String,
    /// If it is about one node: nothing is sent while that is in maintenance.
    pub node: Option<String>,
}

/// The answer to a condition. Whatever is not in it is good.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Findings {
    /// Worst first.
    pub bad: Vec<Bad>,
    /// Subjects about which nothing can be said now.
    pub unknown: HashSet<String>,
    /// Nothing can be said about any subject that is not bad.
    pub incomplete: bool,
}

impl Findings {
    #[must_use]
    pub fn not_known() -> Self {
        Self {
            incomplete: true,
            ..Self::default()
        }
    }
}

/// The part of an incident that decides what happens next.
#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    pub subject: String,
    pub state: IncidentState,
    pub started_at: DateTime<Utc>,
    pub good_since: Option<DateTime<Utc>>,
    /// When it was last known to be bad.
    pub bad_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// A new incident; `open` if the rule does not wait.
    Start { bad: Bad, open: bool },
    /// It has lasted long enough.
    Open(Bad),
    /// Still bad.
    Update(Bad),
    /// Not bad now, but perhaps soon again.
    Good(String),
    /// Over.
    Resolve(String),
    /// It was too short to become an incident.
    Forget(String),
}

/// What happens to the incidents of a rule that are not resolved. Subjects that nothing
/// is known about stay as they are, except that one which did not last long enough yet is
/// not kept for longer than the recovery takes.
#[must_use]
pub fn next_steps(
    for_secs: i32,
    findings: &Findings,
    current: &[Course],
    now: DateTime<Utc>,
) -> Vec<Next> {
    let duration = Duration::seconds(for_secs.into());
    let recovery = duration.max(Duration::seconds(MIN_RECOVERY_SECS));
    let known: HashMap<&str, &Course> = current.iter().map(|c| (c.subject.as_str(), c)).collect();
    let mut room = MAX_INCIDENTS_PER_RULE.saturating_sub(current.len());
    let mut seen = HashSet::new();
    let mut steps = vec![];
    for bad in &findings.bad {
        if !seen.insert(bad.subject.as_str()) {
            continue;
        }
        let bad = bad.clone();
        steps.push(match known.get(bad.subject.as_str()) {
            None if room == 0 => continue,
            None => {
                room -= 1;
                let open = duration.is_zero();
                Next::Start { bad, open }
            }
            Some(c) if c.state == IncidentState::Pending && now - c.started_at >= duration => {
                Next::Open(bad)
            }
            Some(_) => Next::Update(bad),
        });
    }
    for c in current {
        if seen.contains(c.subject.as_str()) {
            continue;
        }
        let subject = c.subject.clone();
        if findings.incomplete || findings.unknown.contains(&c.subject) {
            if c.state == IncidentState::Pending && now - c.bad_at > recovery {
                steps.push(Next::Forget(subject));
            }
            continue;
        }
        steps.push(match (c.state, c.good_since) {
            (IncidentState::Pending, _) => Next::Forget(subject),
            (_, Some(since)) if now - since >= recovery => Next::Resolve(subject),
            (_, Some(_)) => continue,
            (_, None) => Next::Good(subject),
        });
    }
    steps
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Incident {
    pub id: i64,
    /// `None` after the rule was deleted.
    pub rule_id: Option<Uuid>,
    pub rule: String,
    pub subject: String,
    pub state: IncidentState,
    pub severity: Severity,
    pub summary: String,
    pub value: Option<f64>,
    pub started_at: DateTime<Utc>,
    pub opened_at: Option<DateTime<Utc>>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub acknowledged_by: Option<String>,
    pub acknowledged_at: Option<DateTime<Utc>>,
    pub silenced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IncidentEvent {
    pub at: DateTime<Utc>,
    pub kind: String,
    pub actor: Option<String>,
    pub text: String,
}

/// Something that happened around an incident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContextEntry {
    pub at: DateTime<Utc>,
    /// `config_version`, `deployment` or `maintenance`.
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Silence {
    pub id: Uuid,
    pub rule_id: Option<Uuid>,
    pub subject: Option<String>,
    pub until: DateTime<Utc>,
    pub reason: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSilence {
    pub rule_id: Option<Uuid>,
    pub subject: Option<String>,
    pub until: DateTime<Utc>,
    pub reason: String,
}

impl NewSilence {
    /// # Errors
    /// Says what is not allowed.
    pub fn checked(self, now: DateTime<Utc>) -> DomainResult<Self> {
        let subject = filter(self.subject, "subject")?;
        if self.rule_id.is_none() && subject.is_none() {
            return Err(DomainError::validation("choose a rule, a subject or both"));
        }
        if self.until <= now || self.until > now + Duration::days(MAX_SILENCE_DAYS) {
            return Err(DomainError::validation(
                "until must be in the future, at most 30 days ahead",
            ));
        }
        let reason = checked_text(&self.reason, "reason", 200)?;
        Ok(Self {
            subject,
            reason,
            ..self
        })
    }
}

/// # Errors
/// If it is empty or too long.
pub fn checked_text(text: &str, name: &str, max: usize) -> DomainResult<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > max || text.contains('\0') {
        return Err(DomainError::validation(format!(
            "{name} must have 1 to {max} characters"
        )));
    }
    Ok(text.into())
}

#[cfg(test)]
#[path = "alert_tests.rs"]
mod tests;
