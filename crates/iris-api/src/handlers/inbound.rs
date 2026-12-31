//! Inbound endpoints (US5): inbound-route CRUD (`webhook:*`) and the rspamd
//! results view (`rspamd:read`).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::lmtp::{host_of, LmtpTarget, KIND as LMTP};
use iris_core::repo::NewInboundRoute;
use iris_core::{DomainError, DomainResult, ErrorKind, InboundRoute, Permission};
use iris_selftest::lmtp::probe;
use iris_selftest::report::{CheckCategory, CheckResult};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::pagination::AdminQuery;
use crate::state::{AppState, Services};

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
    shares_a_server(svc, &b, None).await?;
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
    shares_a_server(svc, &b, Some(rid)).await?;
    let r = svc.inbound.update(rid, b.into_new(enc)).await?;
    Ok(Json(json!({ "data": route_json(&r) })))
}

pub async fn delete_route(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::WebhookWrite)?;
    let svc = s.services()?;
    svc.inbound.delete(id(&pid)?).await?;
    record_action(
        svc,
        &u,
        "inbound_route.delete",
        ("inbound_route", pid),
        true,
        json!({}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_rspamd(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AdminQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RspamdRead)?;
    let page = s.services()?.rspamd.search(q.search()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "message_id": r.message_id, "score": r.score, "action": r.action,
            "symbols": r.symbols, "occurred_at": r.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

/// KumoMTA keeps one connection setup per server, whatever the port or the protocol. Two
/// routes to one server that differ in those could take each other's (spec 042).
async fn shares_a_server(svc: &Services, new: &RouteBody, own: Option<Uuid>) -> DomainResult<()> {
    let reaches = |kind: &str| kind == LMTP || kind == "forward";
    if !reaches(&new.kind) {
        return Ok(());
    }
    let host = host_of(&new.destination);
    let same_way = |r: &InboundRoute| {
        let same_port = r
            .destination
            .trim()
            .eq_ignore_ascii_case(new.destination.trim());
        r.kind == new.kind && (r.kind != LMTP || same_port)
    };
    let routes = svc.inbound.list().await?;
    let other = routes.iter().find(|r| {
        Some(r.id) != own && reaches(&r.kind) && host_of(&r.destination) == host && !same_way(r)
    });
    match other {
        Some(r) => Err(DomainError::validation(format!(
            "the route for {} already uses the server {host} with another port or delivery; \
             a server can take LMTP routes on one port, or forward routes, not both",
            r.domain
        ))),
        None => Ok(()),
    }
}

/// The name this node gives a mailbox server.
fn own_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|n| {
            !n.is_empty()
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-.".contains(c))
        })
        .unwrap_or_else(|| "iris".into())
}

/// Whether the mailbox server of an LMTP route answers, tried from this node (spec 042).
/// The server is the stored one of the route: the request cannot name another.
#[utoipa::path(
    post, path = "/api/v1/inbound-routes/{id}/test", tag = "inbound",
    params(("id" = String, Path, description = "The inbound route")),
    responses(
        (status = 200, description = "`ok` with the greeting of the server, or not `ok` with the reason"),
        (status = 404, description = "No such route"),
        (status = 409, description = "`NOT_LMTP`: the route delivers another way"),
    ),
)]
pub async fn test_route(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::WebhookWrite)?;
    let rid = id(&pid)?;
    let routes = s.services()?.inbound.list().await?;
    let route = routes
        .into_iter()
        .find(|r| r.id == rid)
        .ok_or_else(|| DomainError::not_found("inbound route not found"))?;
    if route.kind != LMTP {
        let text = "only an LMTP route has a server to test";
        return Err(DomainError::new(ErrorKind::Conflict, "NOT_LMTP", text).into());
    }
    let target = LmtpTarget::parse(&route.destination)?;
    let answer = probe(&target.host, target.port, &own_name()).await;
    let detail = json!({ "destination": route.destination, "ok": answer.is_ok() });
    let about = ("inbound_route", pid);
    record_action(s.services()?, &u, "inbound_route.test", about, true, detail).await;
    let data = match answer {
        Ok(a) => json!({ "ok": true, "greeting": a.greeting, "millis": a.millis }),
        Err(reason) => json!({ "ok": false, "reason": reason }),
    };
    Ok(Json(json!({ "data": data })))
}

/// For Self Test: every enabled LMTP route, tried from this node.
pub(crate) async fn checks(svc: &Services) -> DomainResult<Vec<CheckResult>> {
    let routes = svc.inbound.list().await?;
    let lmtp = routes.iter().filter(|r| r.enabled && r.kind == LMTP);
    let name = own_name();
    Ok(futures::future::join_all(lmtp.map(|r| check(r, &name))).await)
}

async fn check(route: &InboundRoute, name: &str) -> CheckResult {
    let (category, check) = (CheckCategory::Routing, "Mailbox server (LMTP)");
    let label = format!("{} to {}", route.domain, route.destination);
    let tried = match LmtpTarget::parse(&route.destination) {
        Ok(t) => probe(&t.host, t.port, name).await,
        Err(e) => Err(e.to_string()),
    };
    match tried {
        Ok(a) => CheckResult::pass(category, label, check, Some(a.greeting)),
        Err(reason) => {
            let hint = "Mail of this route waits until the mailbox server answers. Check the \
                        address and port of the route, and that the server accepts LMTP from this node.";
            CheckResult::fail(category, label, check, Some(reason), hint)
        }
    }
}
