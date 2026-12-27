//! Looking things up in the suppression list, and taking over other lists (spec 018).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::entity::SuppressionEntry;
use crate::model::{Page, Pagination};
use crate::suppression_import::ImportRow;
use crate::DomainResult;

/// `source` of an imported entry.
pub const SUPPRESSION_SOURCE_IMPORT: &str = "import";

#[derive(Debug, Clone, Default)]
pub struct SuppressionFilter {
    /// Part of the address, any letter case. Empty: all.
    pub search: String,
    /// Empty: all.
    pub source: String,
    /// Part of the reason, any letter case. Empty: all.
    pub reason: String,
    /// `None`: also expired ones.
    pub active: Option<bool>,
}

/// What made Iris suppress an address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuppressionCause {
    pub at: DateTime<Utc>,
    /// `Bounce`, `Expiration`, `Bounce message` or `Complaint`.
    pub kind: String,
    pub response: String,
}

/// Unclear failures since the last delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SoftBounces {
    pub count: i32,
    pub last_at: DateTime<Utc>,
}

/// Failures that one of the operator's rules counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleBounces {
    pub pattern: String,
    pub count: i32,
    /// Suppresses with so many.
    pub limit: i32,
    pub last_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecentResult {
    pub at: DateTime<Utc>,
    pub kind: String,
    pub response: String,
}

#[derive(Debug, Clone, Default)]
pub struct SuppressionLookup {
    /// Of all mail classes and spellings; those in force first, the longest first.
    pub entries: Vec<SuppressionEntry>,
    /// Of the first entry.
    pub cause: Option<SuppressionCause>,
    pub soft_bounces: Option<SoftBounces>,
    pub rule_bounces: Vec<RuleBounces>,
    /// Newest first.
    pub recent: Vec<RecentResult>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ImportCounts {
    pub added: u64,
    pub unchanged: u64,
    pub updated: u64,
}

#[async_trait]
pub trait SuppressionDirectory: Send + Sync {
    /// Newest first.
    async fn search(
        &self,
        filter: &SuppressionFilter,
        page: Pagination,
    ) -> DomainResult<Page<SuppressionEntry>>;
    /// `with_mail`: also cause and recent results, which come from Mail Logs.
    async fn lookup(&self, address: &str, with_mail: bool) -> DomainResult<SuppressionLookup>;
    /// All or nothing. Without `replace`, an entry in force is only ever made to last
    /// longer, and one made by hand stays as it is.
    async fn import(&self, rows: Vec<ImportRow>, replace: bool) -> DomainResult<ImportCounts>;
    /// Up to `limit` entries after the one with the id `after`, in the order of their ids.
    async fn export(
        &self,
        filter: &SuppressionFilter,
        after: Option<Uuid>,
        limit: i64,
    ) -> DomainResult<Vec<SuppressionEntry>>;
}
