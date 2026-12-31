//! One message, from its submission to its last attempt (spec 041).

use axum::extract::{Path, State};
use axum::Json;
use iris_core::investigation::{investigate, Known};
use iris_core::{DomainError, Permission};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[utoipa::path(get, path = "/api/v1/messages/{message_id}/investigation",
    params(("message_id" = String, Path, description = "KumoMTA's id of the message")), responses(
    (status = 200, description = "How the message was submitted, routed and signed, and every \
        attempt, as recorded when it happened. A part that was not recorded is null or empty, \
        never filled in from the configuration of now. `exists` says whether a recorded name is \
        still in the configuration. `recording.facts_now`: whether new mail gets these facts"),
    (status = 403, description = "`mail:read` is missing"),
    (status = 404, description = "Nothing is known about it"),
))]
pub async fn investigation(
    State(s): State<AppState>,
    u: AuthUser,
    Path(message_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let svc = s.services()?;
    let not_found = || DomainError::not_found("nothing is known about this message");
    if message_id.contains('\0') {
        return Err(not_found().into());
    }
    let (rows, known, records_facts) = tokio::try_join!(
        svc.messages.fact_rows(&message_id),
        svc.messages.known(),
        svc.policy.records_message_facts(),
    )?;
    let known = Known {
        records_facts,
        ..known
    };
    let found = investigate(&message_id, &rows, &known).ok_or_else(not_found)?;
    Ok(Json(json!({ "data": found })))
}

#[utoipa::path(get, path = "/api/v1/messages/filters", responses(
    (status = 200, description = "What the search filters with a choice offer, and since when \
        messages have the facts of `record_message_facts` (`facts_since`, null: none yet)"),
    (status = 403, description = "`mail:read` is missing"),
))]
pub async fn filters(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let values = s.services()?.messages.filter_values().await?;
    Ok(Json(json!({ "data": values })))
}
