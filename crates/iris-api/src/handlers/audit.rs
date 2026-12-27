//! `/audit` handler (US1): read the audit log (`audit:read`).

use axum::extract::{Query, State};
use axum::Json;
use iris_core::Permission;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::pagination::AdminQuery;
use crate::state::AppState;

pub async fn list_audit(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<AdminQuery>,
) -> Result<Json<Value>, ApiError> {
    user.require(Permission::AuditRead)?;
    let page = state.services()?.audit.search(q.search()).await?;
    let data: Vec<Value> = page
        .items
        .iter()
        .map(|e| {
            json!({
                "id": e.id.to_string(),
                "occurred_at": e.occurred_at.to_rfc3339(),
                "actor_email": e.actor_email,
                "action": e.action,
                "target_type": e.target_type,
                "target_id": e.target_id,
                "success": e.success,
                "detail": safe_detail(&e.detail),
            })
        })
        .collect();
    Ok(Json(json!({
        "data": data,
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

/// Earlier entries may include nested settings. Strip sensitive fields even
/// when they occur inside arrays and leave the stored audit trail intact.
fn safe_detail(detail: &Value) -> Value {
    match detail {
        Value::Array(values) => Value::Array(values.iter().map(safe_detail).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter_map(|(key, value)| {
                    let normalized = key.to_ascii_lowercase().replace(['_', '-'], "");
                    let sensitive = [
                        "password",
                        "passwd",
                        "secret",
                        "token",
                        "authorization",
                        "cookie",
                        "privatekey",
                        "apikey",
                        "credential",
                        "raw",
                        "passphrase",
                        "otp",
                        "bearer",
                    ]
                    .iter()
                    .any(|marker| normalized.contains(marker));
                    (!sensitive).then(|| (key.clone(), safe_detail(value)))
                })
                .collect(),
        ),
        value => value.clone(),
    }
}
