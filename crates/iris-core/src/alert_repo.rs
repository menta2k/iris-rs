//! Where alert rules and incidents are kept (spec 015).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::alert::{
    AlertKind, AlertRule, AlertRuleSettings, ContextEntry, Findings, Incident, IncidentEvent,
    IncidentState, NewSilence, Params, Severity, Silence,
};
use crate::DomainResult;

/// Answers the questions of alert rules.
#[async_trait]
pub trait AlertConditions: Send + Sync {
    async fn find(&self, kind: AlertKind, params: &Params) -> DomainResult<Findings>;
}

#[derive(Debug, Clone, Default)]
pub struct IncidentFilter {
    /// Without one, all but those that are only pending.
    pub state: Option<IncidentState>,
    pub severity: Option<Severity>,
    pub limit: i64,
    pub offset: i64,
}

/// Open incidents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AlertSummary {
    pub critical: i64,
    pub warning: i64,
    pub info: i64,
    /// Those of them that nobody has acknowledged.
    pub unacknowledged: i64,
}

/// A notification that is due, for one channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub id: Uuid,
    pub channel_id: Uuid,
    /// `opened`, `reminder-<n>` or `resolved`.
    pub event: String,
    /// Why the incident ended, if it did.
    pub end: Option<String>,
    pub incident: Incident,
}

#[async_trait]
pub trait AlertRepository: Send + Sync {
    async fn rules(&self) -> DomainResult<Vec<AlertRule>>;
    async fn create_rule(&self, new: &AlertRuleSettings) -> DomainResult<AlertRule>;
    /// Conflict if the rule is not as `old` any more. Turning it off ends its incidents.
    async fn update_rule(
        &self,
        id: Uuid,
        old: &AlertRuleSettings,
        new: &AlertRuleSettings,
    ) -> DomainResult<AlertRule>;
    /// Its incidents end.
    async fn delete_rule(&self, id: Uuid) -> DomainResult<()>;

    /// Record what a condition says now, and what is to be sent because of it, at once.
    async fn apply(&self, rule: Uuid, findings: &Findings) -> DomainResult<()>;
    /// Deletes incidents that ended long ago, and silences.
    async fn clean_up(&self) -> DomainResult<()>;

    async fn incidents(&self, filter: &IncidentFilter) -> DomainResult<(Vec<Incident>, i64)>;
    async fn incident(&self, id: i64) -> DomainResult<Option<Incident>>;
    /// Oldest first.
    async fn events(&self, id: i64) -> DomainResult<Vec<IncidentEvent>>;
    /// What was changed between the times, oldest first. If it is too much, what is closest
    /// to `around`.
    async fn context(
        &self,
        from: DateTime<Utc>,
        around: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> DomainResult<Vec<ContextEntry>>;
    async fn summary(&self) -> DomainResult<AlertSummary>;
    /// Conflict if it is over.
    async fn acknowledge(&self, id: i64, by: &str) -> DomainResult<Incident>;
    async fn note(&self, id: i64, by: &str, text: &str) -> DomainResult<()>;

    async fn silences(&self) -> DomainResult<Vec<Silence>>;
    async fn silence(&self, new: &NewSilence, by: &str) -> DomainResult<Silence>;
    async fn end_silence(&self, id: Uuid) -> DomainResult<()>;

    /// Take notifications that are due. Nobody else gets them for two minutes.
    async fn claim(&self, limit: i64) -> DomainResult<Vec<Delivery>>;
    async fn sent(&self, id: Uuid, text: &str) -> DomainResult<()>;
    /// It is tried again for an hour, unless `give_up`.
    async fn failed(&self, id: Uuid, text: &str, give_up: bool) -> DomainResult<()>;
}
