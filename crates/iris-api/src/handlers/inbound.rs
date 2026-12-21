//! Inbound endpoints (US5): inbound-route CRUD (`webhook:*`) and the rspamd
//! results view (`rspamd:read`).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::model::Pagination;
use iris_core::repo::NewInboundRoute;
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

#[derive(Debug, Deserialize)]
pub struct RouteBody {
    pub domain: String,
    #[serde(default = "maildir")]
    pub kind: String,
    #[serde(default)]
    pub destination: String,
    #[serde(default = "off")]
    pub spam_scan: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn maildir() -> String {
    "maildir".into()
}
fn off() -> String {
    "off".into()
}
fn yes() -> bool {
    true
}

impl RouteBody {
    fn into_new(self) -> NewInboundRoute {
        NewInboundRoute {
            domain: self.domain,
            kind: self.kind,
            destination: self.destination,
            spam_scan: self.spam_scan,
            enabled: self.enabled,
        }
    }
}

fn route_json(r: &iris_core::InboundRoute) -> Value {
    json!({
        "id": r.id, "domain": r.domain, "type": r.kind, "destination": r.destination,
        "spam_scan": r.spam_scan, "enabled": r.enabled,
    })
}

pub async fn list_routes(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::WebhookRead)?;
    let items = s.services()?.inbound.list().await?;
    Ok(Json(
        json!({ "data": items.iter().map(route_json).collect::<Vec<_>>() }),
    ))
}

pub async fn create_route(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RouteBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::WebhookWrite)?;
    let r = s.services()?.inbound.create(b.into_new()).await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": route_json(&r) }))))
}

pub async fn update_route(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<RouteBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::WebhookWrite)?;
    let r = s
        .services()?
        .inbound
        .update(id(&pid)?, b.into_new())
        .await?;
    Ok(Json(json!({ "data": route_json(&r) })))
}

pub async fn delete_route(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::WebhookWrite)?;
    s.services()?.inbound.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Default, Deserialize)]
pub struct PageQ {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

pub async fn list_rspamd(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RspamdRead)?;
    let page = s
        .services()?
        .rspamd
        .list(Pagination {
            page: q.page.unwrap_or(1),
            page_size: q.page_size.unwrap_or(50),
        })
        .await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "message_id": r.message_id, "score": r.score, "action": r.action,
            "symbols": r.symbols, "occurred_at": r.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}
