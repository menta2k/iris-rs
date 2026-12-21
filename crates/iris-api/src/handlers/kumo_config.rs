//! KumoMTA config endpoints (US2): preview, apply (reload/restart), applied,
//! status; plus `/service-control`. Apply is gated by `vmta:write`; service
//! control by `service:control`. Both are audited (apply via `PolicyService`).

use axum::extract::State;
use axum::Json;
use iris_core::repo::NewAuditEntry;
use iris_core::Permission;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

pub async fn preview(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let r = s.services()?.policy.preview().await?;
    Ok(Json(json!({
        "content": r.content,
        "checksum": r.checksum,
        "init_checksum": r.init_checksum,
        "lint_issues": r.lint_issues,
        "valid": r.is_valid(),
    })))
}

pub async fn apply(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    // 002-cluster-ha US3 (FR-008/FR-011, research D4): fence config apply. Only
    // the quorum-backed leader may apply, AND the apply commits a monotonic epoch
    // (= the Raft term) via compare-and-set, so a leader that was deposed between
    // the leadership check and the write is still fenced out. Single-node mode
    // uses the permanent-leader shim at a fixed term, so this is a no-op there.
    let svc = s.services()?;
    match iris_cluster::gate_apply(&*svc.leadership, &*svc.config_epoch).await? {
        iris_cluster::ApplyGate::NotLeader => {
            return Err(iris_core::DomainError::conflict(
                "this node is not the cluster leader; apply configuration on the leader node",
            )
            .into());
        }
        iris_cluster::ApplyGate::Fenced => {
            return Err(iris_core::DomainError::conflict(
                "this node has been superseded by a newer leader; refusing to apply stale configuration",
            )
            .into());
        }
        iris_cluster::ApplyGate::Granted(_term) => {}
    }
    let outcome = svc.policy.apply(&u.0.email).await?;
    Ok(Json(json!({
        "request_id": Uuid::new_v4().to_string(),
        "status": "applied",
        "applied_path": outcome.applied_path,
        "restarted": outcome.restarted,
        "manual_restart_required": outcome.manual_restart_required,
        "summary": outcome.summary,
    })))
}

pub async fn applied(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let a = s.services()?.policy.applied().await?;
    Ok(Json(json!({ "data": {
        "content": a.content,
        "checksum": a.checksum,
        "init_checksum": a.init_checksum,
        "applied_at": a.applied_at.map(|t| t.to_rfc3339()),
        "applied_by": a.applied_by,
    } })))
}

pub async fn status(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let st = s.services()?.policy.status().await?;
    Ok(Json(json!({ "data": {
        "drift": st.drift,
        "restart_required": st.restart_required,
        "applied_checksum": st.applied_checksum,
        "current_checksum": st.current_checksum,
        "valid": st.valid,
    } })))
}

#[derive(Debug, Deserialize)]
pub struct ServiceControlBody {
    /// "reload" | "restart"
    pub action: String,
}

pub async fn service_control(
    State(s): State<AppState>,
    u: AuthUser,
    Json(body): Json<ServiceControlBody>,
) -> Result<(axum::http::StatusCode, Json<Value>), ApiError> {
    u.require(Permission::ServiceControl)?;
    let svc = s.services()?;
    let action = match body.action.as_str() {
        "reload" | "restart" => body.action.clone(),
        other => {
            return Err(iris_core::DomainError::validation(format!(
                "unknown service-control action: {other}"
            ))
            .into())
        }
    };
    // Enqueue intent (the service-control worker performs it in US7); record it.
    let actor_id = Uuid::parse_str(&u.0.sub).ok();
    crate::audit::record(
        svc.audit.as_ref(),
        NewAuditEntry {
            actor_user_id: actor_id,
            actor_email: Some(u.0.email.clone()),
            action: format!("service.{action}"),
            target_type: Some("service".into()),
            target_id: Some("kumod".into()),
            success: true,
            detail: json!({ "action": action }),
            request_id: None,
        },
    )
    .await;
    s.publish_event(format!("service-control:{action}"));
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(json!({ "data": { "status": "accepted", "action": action } })),
    ))
}
