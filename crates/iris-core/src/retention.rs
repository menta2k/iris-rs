//! How long recorded data is kept (spec 010 D8).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;

use crate::entity::RetentionPolicy;
use crate::{DomainError, DomainResult};

/// Tables that a policy can be for. Their names become part of SQL, so nothing
/// else may be used.
pub const RETENTION_TABLES: [&str; 5] = [
    "mail_records",
    "mail_events",
    "audit_entries",
    "worker_error_logs",
    "rspamd_filter_results",
];
/// About 100 years.
pub const MAX_RETENTION_DAYS: i32 = 36_500;

/// The audit log is kept at least this long, so that nobody can remove their traces.
pub const MIN_AUDIT_DAYS: i32 = 90;

/// Refuse a policy that cannot be carried out.
///
/// # Errors
/// Says what is wrong.
pub fn check_retention(table: &str, compress_days: i32, drop_days: i32) -> DomainResult<()> {
    if !RETENTION_TABLES.contains(&table) {
        return Err(DomainError::validation(format!(
            "table_name must be one of {}",
            RETENTION_TABLES.join(", ")
        )));
    }
    if !(1..=MAX_RETENTION_DAYS).contains(&drop_days) {
        return Err(DomainError::validation(format!(
            "drop_after_days must be 1 to {MAX_RETENTION_DAYS}"
        )));
    }
    if table == "audit_entries" && drop_days < MIN_AUDIT_DAYS {
        return Err(DomainError::validation(format!(
            "the audit log must be kept for at least {MIN_AUDIT_DAYS} days"
        )));
    }
    if compress_days < 1 || compress_days >= drop_days {
        return Err(DomainError::validation(
            "compress_after_days must be at least 1 and less than drop_after_days",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct RetentionState {
    /// Until an operator confirms, nothing is deleted.
    pub confirmed_at: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    /// A list of [`RetentionResult`].
    pub last_result: Option<Value>,
}

/// What a run did to one table. Data is stored in chunks of a week each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetentionResult {
    pub table: String,
    pub dropped: i64,
    pub compressed: i64,
    pub freed_bytes: i64,
    /// Why it stopped early.
    pub error: Option<String>,
}

#[async_trait]
pub trait RetentionRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>>;
    async fn upsert(
        &self,
        table_name: &str,
        compress_after_days: i32,
        drop_after_days: i32,
    ) -> DomainResult<RetentionPolicy>;
    async fn state(&self) -> DomainResult<RetentionState>;
    /// Allow deleting. Later calls change nothing.
    async fn confirm(&self) -> DomainResult<()>;
    /// Carry out all policies now and record the result. A conflict if this is not
    /// confirmed or already happening.
    async fn run(&self) -> DomainResult<Vec<RetentionResult>>;
    /// Remove what Iris keeps only for its own counting and that is too old to matter.
    /// Not mail history, so it needs no confirmation.
    async fn tidy(&self) -> DomainResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::check_retention;

    #[test]
    fn only_policies_that_can_work() {
        assert!(check_retention("mail_records", 7, 90).is_ok());
        assert!(check_retention("mail_records", 1, 36_500).is_ok());
        for (table, compress, drop) in [
            ("users", 7, 90),
            ("mail_records; DROP TABLE users", 7, 90),
            ("mail_records", 0, 90),
            ("mail_records", 90, 90),
            ("mail_records", 7, 0),
            ("mail_records", -2, -1),
            ("mail_records", 7, 36_501),
            ("audit_entries", 7, 89),
        ] {
            assert!(
                check_retention(table, compress, drop).is_err(),
                "{table} {compress} {drop}"
            );
        }
    }
}
