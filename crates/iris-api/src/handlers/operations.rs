//! Operations endpoints (US7): dashboard, global
//! settings, subject classifications, event processors (+test), retention
//! (+run), system monitor (+test), and the sender diagnosis.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::entity::{GlobalSettings, MonitorSettings};
use iris_core::return_address::normalize_bounce_domain;
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

// ---- Dashboard ----

pub async fn dashboard_summary(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let svc = s.services()?;
    let summary = svc.dashboard.summary().await?;
    Ok(Json(json!({ "data": {
        "total_messages": summary.total_messages,
        "bounces": summary.bounces,
        "suppressions": summary.suppressions,
        "probes": summary.probes,
        "counted_from": summary.counted_from,
        "workers_healthy": super::workers::healthy(svc).await?,
    } })))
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

// ---- Global settings ----

#[utoipa::path(get, path = "/api/v1/global-settings", responses(
    (status = 200, description = "The settings, and in `applies` whether a change is `live` \
        (within 10 seconds) or needs Apply config (`apply`). `shared_limits` says for \
        `cluster_throttles` whether there is a cluster (`clustered`), without which it has no effect, and \
        whether the file of this node turns it on (`from_file`)"),
    (status = 403, description = "`settings:read` is missing"),
))]
pub async fn get_global_settings(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let svc = s.services()?;
    let g = svc.global_settings.get().await?;
    Ok(Json(settings_json(svc, &g)))
}

/// The settings, and for each whether a change is `live` (followed by every node
/// within 10 seconds) or needs Apply config.
fn settings_json(svc: &Services, g: &GlobalSettings) -> Value {
    let (clustered, from_file) = svc.policy.shared_limits_source();
    json!({
        "data": g,
        "applies": {
            "bounce_domain": "apply",
            "signed_return_addresses": "apply",
            "suppression_ttl_secs": "live",
            "auto_suppress_hard_bounces": "live",
            "soft_bounce_threshold": "live",
            "fbl_require_verification": "live",
            "record_message_events": "apply",
            "cluster_throttles": "apply",
            "add_message_id": "apply",
            "record_message_facts": "apply",
            "max_retry_secs": "apply",
            "check_dns_servers": "live",
        },
        "shared_limits": { "clustered": clustered, "from_file": from_file },
    })
}

/// Ten years. Longer than that is meant to be 0, which never expires.
const MAX_SUPPRESSION_TTL_SECS: i64 = 315_360_000;
const MAX_SOFT_BOUNCE_THRESHOLD: i32 = 1_000;
/// Ten minutes to 30 days.
const RETRY_SECS: std::ops::RangeInclusive<u32> = 600..=2_592_000;

#[derive(Debug, Deserialize)]
pub struct SettingsBody {
    pub bounce_domain: String,
    /// Missing in requests of older clients, which keeps the value.
    pub signed_return_addresses: Option<bool>,
    pub suppression_ttl_secs: i64,
    pub auto_suppress_hard_bounces: bool,
    pub soft_bounce_threshold: i32,
    pub fbl_require_verification: bool,
    /// Missing in requests of older clients, which keeps the value.
    pub record_message_events: Option<bool>,
    /// Missing in requests of older clients, which keeps the value.
    pub cluster_throttles: Option<bool>,
    /// Missing in requests of older clients, which keeps the value.
    pub add_message_id: Option<bool>,
    /// Missing in requests of older clients, which keeps the value.
    pub record_message_facts: Option<bool>,
    /// Seconds; null: as long as KumoMTA retries by itself. Missing in requests of older
    /// clients, which keeps the value.
    #[serde(default, deserialize_with = "super::bounce_rules::given")]
    pub max_retry_secs: Option<Option<i64>>,
    /// `ip` or `ip:port` each; empty: the resolver of the node. Missing in requests of
    /// older clients, which keeps the value.
    pub check_dns_servers: Option<Vec<String>>,
}

impl SettingsBody {
    fn validated(self, old: &GlobalSettings) -> Result<GlobalSettings, DomainError> {
        let bounce_domain = normalize_bounce_domain(&self.bounce_domain)?;
        let signed_return_addresses = self
            .signed_return_addresses
            .unwrap_or(old.signed_return_addresses);
        if signed_return_addresses && bounce_domain.is_empty() {
            return Err(DomainError::validation(
                "signed return addresses need a bounce_domain, such as bounce.{domain}",
            ));
        }
        if !(0..=MAX_SUPPRESSION_TTL_SECS).contains(&self.suppression_ttl_secs) {
            return Err(DomainError::validation(format!(
                "suppression_ttl_secs must be 0 (never expires) to {MAX_SUPPRESSION_TTL_SECS}"
            )));
        }
        if !(0..=MAX_SOFT_BOUNCE_THRESHOLD).contains(&self.soft_bounce_threshold) {
            return Err(DomainError::validation(format!(
                "soft_bounce_threshold must be 0 (off) to {MAX_SOFT_BOUNCE_THRESHOLD}"
            )));
        }
        let max_retry_secs = match self.max_retry_secs {
            None => old.max_retry_secs,
            Some(None) => None,
            Some(Some(secs)) => Some(
                u32::try_from(secs)
                    .ok()
                    .filter(|secs| RETRY_SECS.contains(secs))
                    .ok_or_else(|| {
                        DomainError::validation(
                            "max_retry_secs must be from 600 (10 minutes) to 2592000 (30 days), or empty",
                        )
                    })?,
            ),
        };
        let check_dns_servers = match &self.check_dns_servers {
            None => old.check_dns_servers.clone(),
            Some(entries) => iris_core::dns_servers::parse_dns_servers(entries)?
                .iter()
                .map(ToString::to_string)
                .collect(),
        };
        Ok(GlobalSettings {
            max_retry_secs,
            check_dns_servers,
            bounce_domain,
            signed_return_addresses,
            suppression_ttl_secs: self.suppression_ttl_secs,
            auto_suppress_hard_bounces: self.auto_suppress_hard_bounces,
            soft_bounce_threshold: self.soft_bounce_threshold,
            fbl_require_verification: self.fbl_require_verification,
            record_message_events: self
                .record_message_events
                .unwrap_or(old.record_message_events),
            cluster_throttles: self.cluster_throttles.unwrap_or(old.cluster_throttles),
            add_message_id: self.add_message_id.unwrap_or(old.add_message_id),
            record_message_facts: self
                .record_message_facts
                .unwrap_or(old.record_message_facts),
        })
    }
}

#[utoipa::path(put, path = "/api/v1/global-settings", request_body(
    content = Object, content_type = "application/json", description = "All settings, as in `data` of GET",
), responses(
    (status = 200, description = "The stored settings, as for GET"),
    (status = 400, description = "A value is outside its limits"),
    (status = 403, description = "`settings:write` is missing"),
))]
pub async fn update_global_settings(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<SettingsBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let old = svc.global_settings.get().await?;
    let wanted = b.validated(&old)?;
    let changed = (wanted.signed_return_addresses, &wanted.bounce_domain)
        != (old.signed_return_addresses, &old.bounce_domain);
    if wanted.signed_return_addresses && changed {
        svc.policy.check_bounce_domains(&wanted).await?;
    }
    let new = svc.global_settings.update(wanted).await?;
    crate::audit::record(
        svc.audit.as_ref(),
        iris_core::repo::NewAuditEntry {
            actor_user_id: Uuid::parse_str(&u.0.sub).ok(),
            actor_email: Some(u.0.email.clone()),
            action: "global_settings.update".into(),
            target_type: Some("global_settings".into()),
            target_id: None,
            success: true,
            detail: json!({ "old": old, "new": new }),
            request_id: None,
        },
    )
    .await;
    Ok(Json(settings_json(svc, &new)))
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
    let svc = s.services()?;
    svc.classifications.delete(id(&pid)?).await?;
    record_action(
        svc,
        &u,
        "subject_classification.delete",
        ("subject_classification", pid),
        true,
        json!({}),
    )
    .await;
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
    let svc = s.services()?;
    svc.event_processors.delete(id(&pid)?).await?;
    record_action(
        svc,
        &u,
        "event_processor.delete",
        ("event_processor", pid),
        true,
        json!({}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn test_event_processor(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let exists = svc
        .event_processors
        .list()
        .await?
        .into_iter()
        .any(|p| p.id.to_string() == pid);
    if !exists {
        return Err(DomainError::not_found("event processor not found").into());
    }
    record_action(
        svc,
        &u,
        "event_processor.test",
        ("event_processor", pid),
        false,
        json!({"reason":"not connected"}),
    )
    .await;
    Err(DomainError::conflict(format!(
        "event processors are {}, so there is nothing to test",
        super::integrations::EVENT_PROCESSORS_REASON
    ))
    .into())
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
    #[serde(default = "empty_thresholds")]
    pub thresholds: Value,
}

fn empty_thresholds() -> Value {
    json!({})
}

pub async fn update_monitor(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<MonitorBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    if !b.thresholds.is_object() {
        return Err(DomainError::validation("thresholds must be a JSON object").into());
    }
    let svc = s.services()?;
    let result = svc
        .monitor
        .update(MonitorSettings {
            enabled: b.enabled,
            notify_email: b.notify_email,
            thresholds: b.thresholds,
        })
        .await;
    record_action(
        svc,
        &u,
        "system_monitor.update",
        ("system_monitor", "global".into()),
        result.is_ok(),
        json!({"enabled":b.enabled}),
    )
    .await;
    let m = result?;
    Ok(Json(json!({ "data": m })))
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
