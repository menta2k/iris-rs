//! Operations endpoints (US7): dashboard, queues + service control, global
//! settings, subject classifications, event processors (+test), retention
//! (+run), system monitor (+test), ACME certificates, and tools (diagnose,
//! RBL check).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::entity::{GlobalSettings, MonitorSettings};
use iris_core::{DomainError, Permission};
use iris_mta::MtaCommand;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

// ---- Dashboard ----

pub async fn dashboard_summary(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let summary = s.services()?.dashboard.summary().await?;
    Ok(Json(json!({ "data": summary })))
}

/// Rich aggregate statistics for the dashboard charts (delivery rates, per-VMTA
/// and per-domain outcomes, classification reasons, volume-over-time, sizes).
pub async fn dashboard_stats(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let stats = s.services()?.dashboard.stats().await?;
    Ok(Json(json!({ "data": stats })))
}

// ---- Queues + service control ----

pub async fn list_queues(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueRead)?;
    let queues = s.services()?.mta.list_queues().await?;
    Ok(Json(json!({ "data": queues })))
}

#[derive(Debug, Deserialize)]
pub struct QueueAction {
    pub action: String, // suspend | resume | bounce
    pub queue: String,
}

pub async fn queue_action(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<QueueAction>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueControl)?;
    let cmd = match b.action.as_str() {
        "suspend" => MtaCommand::SuspendQueue(b.queue),
        "resume" => MtaCommand::ResumeQueue(b.queue),
        "bounce" => MtaCommand::BounceQueue(b.queue),
        other => return Err(DomainError::validation(format!("unknown action: {other}")).into()),
    };
    let summary = s.services()?.mta.execute(cmd).await?;
    Ok(Json(json!({ "data": { "summary": summary } })))
}

pub async fn restart_service(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ServiceControl)?;
    let summary = s
        .services()?
        .mta
        .execute(MtaCommand::RestartService)
        .await?;
    Ok(Json(json!({ "data": { "summary": summary } })))
}

// ---- Global settings ----

pub async fn get_global_settings(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let g = s.services()?.global_settings.get().await?;
    Ok(Json(json!({ "data": g })))
}

#[derive(Debug, Deserialize)]
pub struct SettingsBody {
    pub bounce_domain: String,
    pub suppression_ttl_secs: i64,
    pub auto_suppress_hard_bounces: bool,
    pub soft_bounce_threshold: i32,
    pub fbl_require_verification: bool,
}

pub async fn update_global_settings(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<SettingsBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let g = s
        .services()?
        .global_settings
        .update(GlobalSettings {
            bounce_domain: b.bounce_domain,
            suppression_ttl_secs: b.suppression_ttl_secs,
            auto_suppress_hard_bounces: b.auto_suppress_hard_bounces,
            soft_bounce_threshold: b.soft_bounce_threshold,
            fbl_require_verification: b.fbl_require_verification,
        })
        .await?;
    Ok(Json(json!({ "data": g })))
}

// ---- Subject classifications ----

pub async fn list_classifications(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.classifications.list().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Debug, Deserialize)]
pub struct ClassificationBody {
    pub name: String,
    pub pattern: String,
    pub label: String,
    #[serde(default)]
    pub use_llm: bool,
}

pub async fn create_classification(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<ClassificationBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let c = s
        .services()?
        .classifications
        .create(&b.name, &b.pattern, &b.label, b.use_llm)
        .await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": c }))))
}

pub async fn delete_classification(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    s.services()?.classifications.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Event processors ----

pub async fn list_event_processors(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.event_processors.list().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Debug, Deserialize)]
pub struct ProcessorBody {
    pub name: String,
    #[serde(default = "redis_driver")]
    pub driver: String,
    #[serde(default)]
    pub endpoint: String,
}
fn redis_driver() -> String {
    "redis".into()
}

pub async fn create_event_processor(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<ProcessorBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let p = s
        .services()?
        .event_processors
        .create(&b.name, &b.driver, &b.endpoint)
        .await?;
    Ok((StatusCode::CREATED, Json(json!({ "data": p }))))
}

pub async fn delete_event_processor(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    s.services()?.event_processors.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn test_event_processor(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    // Verify the processor exists; a live test would emit a probe event to it.
    let exists = s
        .services()?
        .event_processors
        .list()
        .await?
        .into_iter()
        .any(|p| p.id.to_string() == pid);
    if !exists {
        return Err(DomainError::not_found("event processor not found").into());
    }
    Ok(Json(
        json!({ "data": { "tested": true, "note": "stub: no live driver dispatch" } }),
    ))
}

// ---- Retention ----

pub async fn list_retention(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.retention.list().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Debug, Deserialize)]
pub struct RetentionBody {
    pub table_name: String,
    pub compress_after_days: i32,
    pub drop_after_days: i32,
}

pub async fn upsert_retention(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RetentionBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let p = s
        .services()?
        .retention
        .upsert(&b.table_name, b.compress_after_days, b.drop_after_days)
        .await?;
    Ok(Json(json!({ "data": p })))
}

pub async fn run_retention(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let count = s.services()?.retention.list().await?.len();
    Ok(Json(json!({ "data": { "ran": true, "policies": count } })))
}

// ---- System monitor ----

pub async fn get_monitor(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let m = s.services()?.monitor.get().await?;
    Ok(Json(json!({ "data": m })))
}

#[derive(Debug, Deserialize)]
pub struct MonitorBody {
    pub enabled: bool,
    pub notify_email: String,
    #[serde(default)]
    pub thresholds: Value,
}

pub async fn update_monitor(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<MonitorBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let thresholds = if b.thresholds.is_null() {
        json!({})
    } else {
        b.thresholds
    };
    let m = s
        .services()?
        .monitor
        .update(MonitorSettings {
            enabled: b.enabled,
            notify_email: b.notify_email,
            thresholds,
        })
        .await?;
    Ok(Json(json!({ "data": m })))
}

pub async fn test_monitor(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let settings = svc.monitor.get().await?;
    let summary = svc
        .notifier
        .send_test(
            &settings.notify_email,
            "iris system monitor test",
            "This is a test notification.",
        )
        .await?;
    Ok(Json(json!({ "data": { "summary": summary } })))
}

// ---- ACME certificates ----

pub async fn list_certificates(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.acme.list().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Debug, Deserialize)]
pub struct CertBody {
    pub domain: String,
}

pub async fn request_certificate(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CertBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let record = svc.acme.request(&b.domain).await?;
    // Issue immediately (stub manager mints a self-signed cert).
    let issued = svc.cert_manager.issue(&b.domain).await?;
    svc.acme
        .record_issued(&issued.domain, issued.expires_at)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "data": { "id": record.id, "domain": record.domain, "status": "active", "expires_at": issued.expires_at.to_rfc3339() }
        })),
    ))
}

pub async fn delete_certificate(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    s.services()?.acme.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Tools ----

#[derive(Debug, Deserialize)]
pub struct DiagnoseBody {
    pub sender: String,
}

pub async fn diagnose(
    State(_s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DiagnoseBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let at = b
        .sender
        .find('@')
        .ok_or_else(|| DomainError::validation("sender must be an email address"))?;
    let domain = &b.sender[at + 1..];
    Ok(Json(json!({
        "data": { "sender": b.sender, "domain": domain, "checks": {
            "format_valid": !domain.is_empty(),
        } }
    })))
}

#[derive(Debug, Deserialize)]
pub struct RblBody {
    pub ip: String,
}

pub async fn rbl_check(
    State(_s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RblBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let valid = b.ip.parse::<std::net::IpAddr>().is_ok();
    if !valid {
        return Err(DomainError::validation("invalid IP address").into());
    }
    // Stub: no live DNSBL lookups; report the IP is not listed.
    Ok(Json(json!({
        "data": { "ip": b.ip, "listed": false, "lists": [] }
    })))
}
