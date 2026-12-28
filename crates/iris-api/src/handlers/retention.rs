//! How long recorded data is kept (spec 010 US5).

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa::ToSchema;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

const TARGET: &str = "retention";

#[utoipa::path(get, path = "/api/v1/retention", responses((status = 200)))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.retention.list().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RetentionBody {
    /// `mail_records`, `audit_entries`, `worker_error_logs` or `rspamd_filter_results`.
    pub table_name: String,
    /// At least 1, and less than `drop_after_days`.
    pub compress_after_days: i32,
    /// 1 to 36500.
    pub drop_after_days: i32,
}

#[utoipa::path(put, path = "/api/v1/retention", request_body = RetentionBody, responses(
    (status = 200, description = "Saved; used from the next run"),
    (status = 400, description = "Unknown table or unusable limits"),
))]
pub async fn upsert(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RetentionBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let saved = svc
        .retention
        .upsert(&b.table_name, b.compress_after_days, b.drop_after_days)
        .await?;
    let detail = json!({
        "compress_after_days": saved.compress_after_days,
        "drop_after_days": saved.drop_after_days,
    });
    let target = (TARGET, saved.table_name.clone());
    record_action(svc, &u, "retention.update", target, true, detail).await;
    Ok(Json(json!({ "data": saved })))
}

/// Whether deleting is confirmed, and what the last run did.
#[utoipa::path(get, path = "/api/v1/retention/state", responses(
    (status = 200, description = "`confirmed_at`, `last_run_at` and `last_result`"),
))]
pub async fn state(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let state = s.services()?.retention.state().await?;
    Ok(Json(json!({ "data": state })))
}

/// Allow old data to be deleted. Needed once after an upgrade from a version that
/// saved policies without using them.
#[utoipa::path(post, path = "/api/v1/retention/confirm", responses((status = 204)))]
pub async fn confirm(State(s): State<AppState>, u: AuthUser) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    svc.retention.confirm().await?;
    let target = (TARGET, "all".to_string());
    record_action(svc, &u, "retention.confirm", target, true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Carry out the policies now.
#[utoipa::path(post, path = "/api/v1/retention/run", responses(
    (status = 200, description = "For each table: chunks `dropped` and `compressed`, `freed_bytes` and `error`"),
    (status = 409, description = "Not confirmed, or already running"),
))]
pub async fn run(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    // A first run can take long. It goes on if the client does not wait for it.
    let task = crate::key_audit::spawn(async move {
        let svc = s.services()?;
        let outcome = svc.retention.run().await;
        let (success, detail) = match &outcome {
            Ok(r) => (r.iter().all(|r| r.error.is_none()), json!({ "tables": r })),
            Err(e) => (false, json!({ "error": e.message })),
        };
        let target = (TARGET, "all".to_string());
        record_action(svc, &u, "retention.run", target, success, detail).await;
        Ok::<_, ApiError>(outcome?)
    });
    let results = task
        .await
        .map_err(|e| DomainError::internal(format!("retention: {e}")))??;
    Ok(Json(json!({ "data": results })))
}
