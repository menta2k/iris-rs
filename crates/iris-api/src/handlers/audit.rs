//! `/audit` handler (US1): read the audit log (`audit:read`).

use axum::extract::{Query, State};
use axum::Json;
use iris_core::Permission;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::handlers::users::PageQuery;
use crate::state::AppState;

pub async fn list_audit(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<PageQuery>,
) -> Result<Json<Value>, ApiError> {
    user.require(Permission::AuditRead)?;
    let page = state.services()?.audit.list(q.pagination()).await?;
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
                "detail": e.detail,
            })
        })
        .collect();
    Ok(Json(json!({
        "data": data,
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}
