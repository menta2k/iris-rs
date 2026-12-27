//! Monitoring endpoints (US6): mailbox account CRUD + set-password + verify,
//! and probe send/list/raw/events. Passwords are AES-GCM encrypted at rest and
//! NEVER returned in any response (spec FR-046).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::model::Pagination;
use iris_core::repo::NewMonitoringAccount;
use iris_core::{DomainError, Permission};
use iris_monitoring::MailboxCredentials;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

fn account_json(a: &iris_core::MonitoringAccount) -> Value {
    // NOTE: password is intentionally absent.
    json!({
        "id": a.id, "provider": a.provider, "protocol": a.protocol, "host": a.host,
        "port": a.port, "username": a.username, "enabled": a.enabled,
    })
}
fn probe_json(p: &iris_core::MonitoringProbe) -> Value {
    json!({
        "id": p.id, "account_id": p.account_id, "subject": p.subject, "token": p.token,
        "status": p.status, "placement": p.placement, "sent_at": p.sent_at.to_rfc3339(),
        "fetched_at": p.fetched_at.map(|t| t.to_rfc3339()),
    })
}

#[derive(Debug, Deserialize)]
pub struct AccountBody {
    pub provider: String,
    #[serde(default = "imap")]
    pub protocol: String,
    pub host: String,
    #[serde(default = "imaps_port")]
    pub port: i32,
    pub username: String,
    pub password: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn imap() -> String {
    "imap".into()
}
fn imaps_port() -> i32 {
    993
}
fn yes() -> bool {
    true
}

pub async fn list_accounts(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MonitoringRead)?;
    let items = s.services()?.monitoring.list_accounts().await?;
    Ok(Json(
        json!({ "data": items.iter().map(account_json).collect::<Vec<_>>() }),
    ))
}

pub async fn create_account(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<AccountBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::MonitoringWrite)?;
    let svc = s.services()?;
    let password_enc = svc.auth.cipher().encrypt_str(&b.password)?;
    let a = svc
        .monitoring
        .create_account(NewMonitoringAccount {
            provider: b.provider,
            protocol: b.protocol,
            host: b.host,
            port: b.port,
            username: b.username,
            password_enc,
            enabled: b.enabled,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": account_json(&a) })),
    ))
}

#[derive(Debug, Deserialize)]
pub struct PasswordBody {
    pub password: String,
}

pub async fn set_password(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<PasswordBody>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::MonitoringWrite)?;
    let svc = s.services()?;
    let enc = svc.auth.cipher().encrypt_str(&b.password)?;
    svc.monitoring.set_password(id(&pid)?, &enc).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_account(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::MonitoringWrite)?;
    s.services()?.monitoring.delete_account(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn verify_account(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MonitoringWrite)?;
    let svc = s.services()?;
    let (account, enc) = svc.monitoring.account_credentials(id(&pid)?).await?;
    let password = svc.auth.cipher().decrypt_str(&enc)?;
    let creds = MailboxCredentials {
        host: account.host,
        port: u16::try_from(account.port).unwrap_or(993),
        username: account.username,
        password,
    };
    let ok = svc.mailbox_fetcher.verify(&creds).await.is_ok();
    Ok(Json(json!({ "data": { "verified": ok } })))
}

#[derive(Debug, Deserialize)]
pub struct ProbeBody {
    pub account_id: String,
    #[serde(default)]
    pub subject: Option<String>,
}

pub async fn send_probe(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<ProbeBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::MonitoringWrite)?;
    let svc = s.services()?;
    let token = format!("iris-{}", Uuid::new_v4().simple());
    let subject = b
        .subject
        .unwrap_or_else(|| format!("iris inbox probe {token}"));
    let probe = svc
        .monitoring
        .create_probe(id(&b.account_id)?, &subject, &token)
        .await?;
    svc.monitoring
        .record_event(probe.id, "queued", json!({ "token": token }))
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": probe_json(&probe) })),
    ))
}

#[derive(Debug, Default, Deserialize)]
pub struct ProbeQ {
    pub account_id: Option<String>,
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}

pub async fn list_probes(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<ProbeQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MonitoringRead)?;
    let account_id = match q.account_id {
        Some(a) => Some(id(&a)?),
        None => None,
    };
    let page = s
        .services()?
        .monitoring
        .list_probes(
            account_id,
            Pagination {
                page: q.page.unwrap_or(1),
                page_size: q.page_size.unwrap_or(50),
            },
        )
        .await?;
    Ok(Json(json!({
        "data": page.items.iter().map(probe_json).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

pub async fn probe_raw(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MonitoringRead)?;
    let raw = s.services()?.monitoring.probe_raw(id(&pid)?).await?;
    Ok(Json(json!({ "data": { "raw": raw } })))
}

pub async fn probe_events(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MonitoringRead)?;
    let events = s.services()?.monitoring.list_events(id(&pid)?).await?;
    Ok(Json(json!({
        "data": events.iter().map(|e| json!({
            "id": e.id, "event": e.event, "detail": e.detail, "occurred_at": e.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
    })))
}
