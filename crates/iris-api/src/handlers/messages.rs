//! Find a message and see what happened to it (spec 012).

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use iris_core::{DomainError, MessageQuery, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa::IntoParams;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

const DEFAULT_DAYS: i64 = 7;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchParams {
    pub recipient: Option<String>,
    pub sender: Option<String>,
    pub message_id: Option<String>,
    /// Default: 7 days before `to`.
    pub from: Option<DateTime<Utc>>,
    /// Default: now.
    pub to: Option<DateTime<Utc>>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

impl SearchParams {
    fn query(self) -> Result<MessageQuery, DomainError> {
        // A minute ahead, because the clocks of the nodes differ.
        let to = self.to.unwrap_or_else(|| Utc::now() + Duration::minutes(1));
        MessageQuery {
            recipient: self.recipient,
            sender: self.sender,
            message_id: self.message_id,
            from: self.from.unwrap_or(to - Duration::days(DEFAULT_DAYS)),
            to,
            page: self.page.unwrap_or(1),
            page_size: self.page_size.unwrap_or(50),
        }
        .checked()
    }
}

#[utoipa::path(get, path = "/api/v1/messages", params(SearchParams), responses(
    (status = 200, description = "Messages, the latest first. `status` is the type of the result, \
        or `Queued`. `meta.truncated`: so much matched that only the newest was looked at"),
    (status = 400, description = "No recipient, sender or message id, or a range over 90 days"),
    (status = 403, description = "`mail:read` is missing"),
))]
pub async fn search(
    State(s): State<AppState>,
    u: AuthUser,
    Query(p): Query<SearchParams>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let query = p.query()?;
    let found = s.services()?.messages.search(&query).await?;
    Ok(Json(json!({
        "data": found.items,
        "meta": {
            "page": query.page,
            "page_size": query.page_size,
            "has_more": found.has_more,
            "truncated": found.truncated,
        },
    })))
}

#[utoipa::path(get, path = "/api/v1/messages/{message_id}",
    params(("message_id" = String, Path, description = "KumoMTA's id of the message")), responses(
    (status = 200, description = "The message, everything recorded about it in order, and whether \
        receptions and failed attempts are being recorded"),
    (status = 403, description = "`mail:read` is missing"),
    (status = 404, description = "Nothing is known about it"),
))]
pub async fn timeline(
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
    let timeline = svc
        .messages
        .timeline(&message_id)
        .await?
        .ok_or_else(not_found)?;
    let details_recorded = svc.policy.records_message_events().await?;
    Ok(Json(json!({ "data": {
        "message": timeline.message,
        "events": timeline.events,
        "details_recorded": details_recorded,
    } })))
}

#[utoipa::path(get, path = "/api/v1/messages/storage-estimate", responses(
    (status = 200, description = "What recording receptions and failed attempts needs, from the \
        mail of the last 7 days"),
    (status = 403, description = "`settings:read` is missing"),
))]
pub async fn storage_estimate(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let estimate = s.services()?.messages.storage_estimate().await?;
    Ok(Json(json!({ "data": estimate })))
}
