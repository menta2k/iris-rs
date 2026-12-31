//! Mail observation endpoints (US3): mail records (filtered, paginated),
//! record detail, next-delivery-attempt, and the worker-error log. Reads only;
//! gated by `mail:read` / `worker-logs:read`.

use axum::extract::{Path, Query, State};
use axum::Json;
use iris_core::model::Pagination;
use iris_core::{MailRecordFilter, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::pagination::AdminQuery;
use crate::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub struct MailQuery {
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    pub source: Option<String>,
    pub q: Option<String>,
    pub kind: Option<String>,
    pub domain: Option<String>,
    pub recipient: Option<String>,
    pub classification: Option<String>,
    /// Name of a routing rule.
    pub rule: Option<String>,
    /// Only mail that no routing rule matched.
    #[serde(default)]
    pub no_rule: bool,
    /// Name of a cause of failures, such as `mailbox_full` (spec 037).
    pub cause: Option<String>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

impl MailQuery {
    fn pagination(&self) -> Pagination {
        Pagination {
            page: self.page.unwrap_or(1),
            page_size: self.page_size.unwrap_or(50),
        }
    }
    fn filter(&self) -> MailRecordFilter {
        MailRecordFilter {
            since: self.since,
            source: self.source.clone(),
            kind: self.kind.clone(),
            domain: self.domain.clone(),
            recipient: self.recipient.clone(),
            classification: self.classification.clone(),
            routing_rule: if self.no_rule {
                Some(String::new())
            } else {
                self.rule.clone().filter(|r| !r.is_empty())
            },
            cause: self.cause.clone().filter(|c| !c.is_empty()),
        }
    }
}

fn mail_json(r: &iris_core::MailRecord) -> Value {
    json!({
        "id": r.id,
        "kumo_id": r.kumo_id,
        "type": r.kind,
        "recipient": r.recipient,
        "sender": r.sender,
        "from_header": r.from_header,
        "domain": r.domain,
        "mailclass": r.mailclass,
        "classification": r.classification,
        "egress_source": r.egress_source,
        "routing_rule": r.routing_rule,
        "cause": r.cause,
        "diagnostic": r.diagnostic,
        "response": r.response,
        "next_attempt": r.next_attempt.map(|t| t.to_rfc3339()),
        "occurred_at": r.occurred_at.to_rfc3339(),
    })
}

pub async fn list_mail(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<MailQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let page = s
        .services()?
        .mail
        .search(
            q.filter(),
            iris_core::model::Search::new(q.pagination(), q.q),
        )
        .await?;
    Ok(Json(json!({
        "data": page.items.iter().map(mail_json).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

pub async fn get_mail(
    State(s): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let id = Uuid::parse_str(&id).map_err(|_| iris_core::DomainError::validation("invalid id"))?;
    let rec = s.services()?.mail.get(id).await?;
    Ok(Json(json!({ "data": mail_json(&rec) })))
}

pub async fn next_attempt(
    State(s): State<AppState>,
    u: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let id = Uuid::parse_str(&id).map_err(|_| iris_core::DomainError::validation("invalid id"))?;
    let at = s.services()?.mail.next_attempt(id).await?;
    Ok(Json(
        json!({ "data": { "next_attempt": at.map(|t| t.to_rfc3339()) } }),
    ))
}

pub async fn list_worker_errors(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AdminQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::WorkerLogsRead)?;
    let page = s.services()?.worker_errors.search(q.search()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|e| json!({
            "id": e.id,
            "worker": e.worker,
            "error": e.error,
            "context": e.context,
            "occurred_at": e.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}
