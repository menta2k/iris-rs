//! Inbox probes: messages to a monitored mailbox, to see where they arrive.

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::entity::{MonitoringAccount, ProbeEvent};
use crate::error::DomainResult;
use crate::model::{Page, Pagination, Search};
use crate::repo::NewMonitoringAccount;

type Timestamp = chrono::DateTime<chrono::Utc>;

/// A placement probe sent to a monitored mailbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonitoringProbe {
    pub id: Uuid,
    pub account_id: Uuid,
    /// Contains the token.
    pub subject: String,
    pub token: String,
    /// `queued`, `sent`, `fetched`, `expired` or `failed`.
    pub status: String,
    /// `inbox`, `spam`, `missing` or `unknown`.
    pub placement: Option<String>,
    /// When it was created, until it is sent.
    pub sent_at: Timestamp,
    pub fetched_at: Option<Timestamp>,
    /// Why it failed, or was last not looked for.
    pub reason: Option<String>,
}

/// What happened to a probe. A probe only moves forward: `queued` to `sent` or
/// `failed`, and `sent` to `fetched` or `expired`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeStep {
    /// KumoMTA accepted the message.
    Sent,
    Failed,
    Fetched {
        placement: &'static str,
        raw: String,
    },
    /// It did not arrive in time, so it counts as missing.
    Expired,
}

/// Monitoring accounts, probes and lifecycle events.
#[async_trait]
pub trait MonitoringRepository: Send + Sync {
    async fn list_accounts(&self) -> DomainResult<Vec<MonitoringAccount>>;
    async fn create_account(&self, new: NewMonitoringAccount) -> DomainResult<MonitoringAccount>;
    async fn set_password(&self, id: Uuid, password_enc: &str) -> DomainResult<()>;
    async fn delete_account(&self, id: Uuid) -> DomainResult<()>;
    /// The encrypted credentials for a connect/verify (never leaves the server).
    async fn account_credentials(&self, id: Uuid) -> DomainResult<(MonitoringAccount, String)>;

    async fn create_probe(
        &self,
        account_id: Uuid,
        subject: &str,
        token: &str,
    ) -> DomainResult<MonitoringProbe>;
    async fn list_probes(
        &self,
        account_id: Option<Uuid>,
        page: Pagination,
    ) -> DomainResult<Page<MonitoringProbe>> {
        self.search_probes(account_id, Search::new(page, None))
            .await
    }
    async fn search_probes(
        &self,
        account_id: Option<Uuid>,
        search: Search,
    ) -> DomainResult<Page<MonitoringProbe>>;
    async fn get_probe(&self, id: Uuid) -> DomainResult<MonitoringProbe>;
    async fn probe_raw(&self, id: Uuid) -> DomainResult<Option<String>>;
    /// Probes that are `queued` or `sent`, oldest first.
    async fn open_probes(&self) -> DomainResult<Vec<MonitoringProbe>>;
    /// Take a step. False if the probe is no longer where the step starts.
    async fn advance_probe(&self, id: Uuid, step: ProbeStep) -> DomainResult<bool>;
    async fn record_event(&self, probe_id: Uuid, event: &str, detail: Value) -> DomainResult<()>;
    async fn list_events(&self, probe_id: Uuid) -> DomainResult<Vec<ProbeEvent>>;
}
