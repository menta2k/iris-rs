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
    /// `address` | `domain` (US4, FR-033); empty defaults to `domain`.
    #[serde(default)]
    pub match_kind: String,
    /// US4: sign webhook POSTs with an HMAC (secret from kumod env at runtime).
    #[serde(default)]
    pub webhook_sign: bool,
    /// Write-only plaintext signing secret (FR-032). Encrypted at this boundary and
    /// never echoed back. Omit on update to keep the stored secret unchanged.
    #[serde(default)]
    pub webhook_secret: Option<String>,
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
    /// Build the domain record, carrying the already-encrypted signing secret.
    fn into_new(self, webhook_secret_enc: String) -> NewInboundRoute {
        NewInboundRoute {
            domain: self.domain,
            kind: self.kind,
            destination: self.destination,
            spam_scan: self.spam_scan,
            match_kind: self.match_kind,
            webhook_sign: self.webhook_sign,
            webhook_secret_enc,
            enabled: self.enabled,
        }
    }
}

fn route_json(r: &iris_core::InboundRoute) -> Value {
    // `type` is the historical response key; `kind` mirrors it so the UI edit form
    // (whose field key is `kind`) pre-fills the delivery type correctly. The
    // webhook signing secret is intentionally never returned.
    json!({
        "id": r.id, "domain": r.domain, "type": r.kind, "kind": r.kind,
        "destination": r.destination, "spam_scan": r.spam_scan, "match_kind": r.match_kind,
        "webhook_sign": r.webhook_sign, "enabled": r.enabled,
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
    let svc = s.services()?;
    // Encrypt the signing secret at the boundary; the plaintext never leaves here.
    let enc = match b.webhook_secret.as_deref().filter(|s| !s.is_empty()) {
        Some(pt) => svc.auth.cipher().encrypt_str(pt)?,
        None => String::new(),
    };
    let r = svc.inbound.create(b.into_new(enc)).await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": route_json(&r) }))))
}

pub async fn update_route(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<RouteBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::WebhookWrite)?;
    let svc = s.services()?;
    let rid = id(&pid)?;
    // A new plaintext secret is re-encrypted; omitting it keeps the stored token.
    let enc = match b.webhook_secret.as_deref().filter(|s| !s.is_empty()) {
        Some(pt) => svc.auth.cipher().encrypt_str(pt)?,
        None => svc
            .inbound
            .list()
            .await?
            .into_iter()
            .find(|r| r.id == rid)
            .map(|r| r.webhook_secret_enc)
            .unwrap_or_default(),
    };
    let r = svc.inbound.update(rid, b.into_new(enc)).await?;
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
