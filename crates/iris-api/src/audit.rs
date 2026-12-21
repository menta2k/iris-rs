//! Audit helper (spec FR-010): records privileged actions, logging (never
//! failing the request) if the sink errors.

use iris_core::repo::{AuditRepository, NewAuditEntry};

/// Record an audit entry best-effort; a sink failure is logged, not propagated.
pub async fn record(repo: &dyn AuditRepository, entry: NewAuditEntry) {
    if let Err(e) = repo.record(entry).await {
        tracing::error!("failed to write audit entry: {e}");
    }
}
