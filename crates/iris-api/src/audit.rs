//! Audit helper (spec FR-010): records privileged actions, logging (never
//! failing the request) if the sink errors.

use iris_core::repo::{AuditRepository, NewAuditEntry};
use serde_json::Value;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::state::Services;

/// Record an audit entry best-effort; a sink failure is logged, not propagated.
pub async fn record(repo: &dyn AuditRepository, entry: NewAuditEntry) {
    if let Err(e) = repo.record(entry).await {
        tracing::error!("failed to write audit entry: {e}");
    }
}

/// Record what `user` did to a `target` given as type and id.
pub async fn record_action(
    svc: &Services,
    user: &AuthUser,
    action: &str,
    (target_type, target_id): (&str, String),
    success: bool,
    detail: Value,
) {
    let entry = NewAuditEntry {
        actor_user_id: Uuid::parse_str(&user.0.sub).ok(),
        actor_email: Some(user.0.email.clone()),
        action: action.to_string(),
        target_type: Some(target_type.to_string()),
        target_id: Some(target_id),
        success,
        detail,
        request_id: None,
    };
    record(svc.audit.as_ref(), entry).await;
}
