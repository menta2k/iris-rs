//! Deliverability endpoints (US4): DKIM, suppressions, TLS policy, bounce rules
//! with DSN, feedback loops with reports, and DMARC reports. DKIM keys are
//! generated server-side and the private key is encrypted at rest.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::model::Pagination;
use iris_core::repo::{NewDkimDomain, NewSuppression};
use iris_core::{DomainError, Permission};
use iris_secrets::generate_dkim_key;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

#[derive(Debug, Default, Deserialize)]
pub struct PageQ {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}
impl PageQ {
    fn p(&self) -> Pagination {
        Pagination {
            page: self.page.unwrap_or(1),
            page_size: self.page_size.unwrap_or(50),
        }
    }
}

// ---------- DKIM ----------
#[derive(Debug, Deserialize)]
pub struct DkimBody {
    pub domain: String,
    #[serde(default = "default_selector")]
    pub selector: String,
}
fn default_selector() -> String {
    "default".into()
}

pub async fn list_dkim(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let items = s.services()?.dkim.list().await?;
    Ok(Json(json!({ "data": items.iter().map(|d| json!({
        "id": d.id, "domain": d.domain, "selector": d.selector,
        "public_key": d.public_key, "enabled": d.enabled,
        "txt_record": format!("v=DKIM1; k=rsa; p={}", d.public_key),
    })).collect::<Vec<_>>() })))
}

pub async fn create_dkim(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DkimBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::DkimWrite)?;
    let svc = s.services()?;
    // Generate the keypair, encrypt the private key at rest (spec FR-028/FR-046).
    let key = generate_dkim_key()?;
    let txt_record = key.txt_record();
    let enc = svc.auth.cipher().encrypt_str(&key.private_pem)?;
    let d = svc
        .dkim
        .create(NewDkimDomain {
            domain: b.domain,
            selector: b.selector,
            private_key_enc: enc,
            public_key: key.public_b64,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": {
        "id": d.id, "domain": d.domain, "selector": d.selector,
        "public_key": d.public_key, "enabled": d.enabled, "txt_record": txt_record,
    } })),
    ))
}

#[derive(Debug, Deserialize)]
pub struct EnabledBody {
    pub enabled: bool,
}

pub async fn set_dkim_enabled(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<EnabledBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimWrite)?;
    let d = s.services()?.dkim.set_enabled(id(&pid)?, b.enabled).await?;
    Ok(Json(
        json!({ "data": { "id": d.id, "enabled": d.enabled } }),
    ))
}

// ---------- Suppressions ----------
#[derive(Debug, Deserialize)]
pub struct SuppressionBody {
    pub address: String,
    #[serde(default)]
    pub mailclass: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub ttl_secs: Option<u64>,
}

pub async fn list_suppressions(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let page = s.services()?.suppressions.list(q.p()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|e| json!({
            "id": e.id, "address": e.address, "mailclass": e.mailclass, "reason": e.reason,
            "source": e.source, "expires_at": e.expires_at.map(|t| t.to_rfc3339()),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

pub async fn create_suppression(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<SuppressionBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let e = s
        .services()?
        .suppressions
        .upsert(NewSuppression {
            address: b.address,
            mailclass: b.mailclass,
            reason: if b.reason.is_empty() {
                "manual".into()
            } else {
                b.reason
            },
            source: "manual".into(),
            ttl_secs: b.ttl_secs,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": { "id": e.id, "address": e.address } })),
    ))
}

pub async fn delete_suppression(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    s.services()?.suppressions.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- TLS policy ----------
#[derive(Debug, Deserialize)]
pub struct TlsBody {
    pub domain: String,
    pub mode: String,
}

pub async fn list_tls(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let items = s.services()?.tls.list().await?;
    Ok(Json(
        json!({ "data": items.iter().map(|t| json!({ "id": t.id, "domain": t.domain, "mode": t.mode })).collect::<Vec<_>>() }),
    ))
}

pub async fn upsert_tls(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<TlsBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimWrite)?;
    let t = s.services()?.tls.upsert(&b.domain, &b.mode).await?;
    Ok(Json(
        json!({ "data": { "id": t.id, "domain": t.domain, "mode": t.mode } }),
    ))
}

// ---------- Bounce rules + DSN ----------
pub async fn list_bounce_rules(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let items = s.services()?.bounces.list().await?;
    Ok(Json(json!({ "data": items.iter().map(|r| json!({
        "id": r.id, "pattern": r.pattern, "classification": r.classification, "action": r.action,
        "min_attempts": r.min_attempts, "suppress_ttl": r.suppress_ttl, "builtin": r.builtin, "enabled": r.enabled,
    })).collect::<Vec<_>>() })))
}

pub async fn reset_bounce_rules(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let n = s.services()?.bounces.reset_defaults().await?;
    Ok(Json(json!({ "data": { "restored": n } })))
}

pub async fn list_dsn(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let page = s.services()?.bounces.list_dsn(q.p()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|d| json!({
            "id": d.id, "verp": d.verp, "recipient": d.recipient,
            "classification": d.classification, "diagnostic": d.diagnostic,
            "occurred_at": d.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

/// The global settings as they are now; nothing is cached between requests.
fn live_settings(svc: &crate::state::Services) -> std::sync::Arc<iris_workers::SettingsProvider> {
    std::sync::Arc::new(iris_workers::SettingsProvider::new(
        svc.global_settings.clone(),
    ))
}

#[derive(Debug, Deserialize)]
pub struct DsnIngestBody {
    #[serde(default)]
    pub verp: Option<String>,
    #[serde(default)]
    pub raw: String,
}

/// Ingest a raw async DSN (delivery-status notification): VERP-decode the
/// recipient from the envelope return-path, classify the failure, record a
/// `dsn_messages` row, and auto-suppress the recipient when the failure is the
/// recipient's own fault. This is the HTTP transport for the DSN pipeline — the bounce
/// catcher (e.g. kumod receiving a DSN at the return-path) posts it here.
pub async fn ingest_dsn(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DsnIngestBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    let ingestor = iris_workers::DsnIngestor::trusted(svc.ingest.clone(), live_settings(svc));
    let outcome = ingestor.ingest(b.verp.as_deref(), &b.raw, None).await?;
    Ok(Json(json!({
        "recipient": outcome.recipient,
        "classification": outcome.classification,
        "suppressed": outcome.suppressed,
    })))
}

/// `/bounces` is the mail-records view filtered to bounce types.
pub async fn list_bounces(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let filter = iris_core::MailRecordFilter {
        kind: Some("Bounce".into()),
        ..Default::default()
    };
    let page = s.services()?.mail.list(filter, q.p()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "recipient": r.recipient, "domain": r.domain,
            "classification": r.classification, "response": r.response,
            "occurred_at": r.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

// ---------- Feedback ----------
#[derive(Debug, Deserialize)]
pub struct FeedbackLoopBody {
    pub domain: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub require_verification: bool,
}

pub async fn list_feedback_loops(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let items = s.services()?.feedback.list_loops().await?;
    Ok(Json(json!({ "data": items.iter().map(|l| json!({
        "id": l.id, "domain": l.domain, "endpoint": l.endpoint,
        "require_verification": l.require_verification, "verified": l.verified,
    })).collect::<Vec<_>>() })))
}

pub async fn upsert_feedback_loop(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<FeedbackLoopBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let l = s
        .services()?
        .feedback
        .upsert_loop(&b.domain, &b.endpoint, b.require_verification)
        .await?;
    Ok(Json(
        json!({ "data": { "id": l.id, "domain": l.domain, "verified": l.verified } }),
    ))
}

pub async fn verify_feedback_loop(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let l = s.services()?.feedback.verify_loop(id(&pid)?).await?;
    Ok(Json(
        json!({ "data": { "id": l.id, "verified": l.verified } }),
    ))
}

pub async fn list_feedback_reports(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let page = s.services()?.feedback.list_reports(q.p()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "feedback_type": r.feedback_type, "original_rcpt": r.original_rcpt,
            "user_agent": r.user_agent, "verified": r.verified, "occurred_at": r.occurred_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

/// Ingest a raw ARF (RFC 5965) feedback-loop complaint: parse it, record a
/// `feedback_reports` row, and conditionally auto-suppress the complainant
/// (gated per loop verification). This is the HTTP transport for the FBL
/// pipeline — the FBL mail handler (e.g. kumod receiving a complaint at the
/// loop address) posts the raw report here. Body is the raw message bytes.
pub async fn ingest_feedback_report(
    State(s): State<AppState>,
    u: AuthUser,
    body: String,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    let ingestor = iris_workers::FblIngestor::new(
        svc.feedback.clone(),
        svc.suppressions.clone(),
        live_settings(svc),
    )
    .with_verp_key(svc.verp_key.clone());
    let outcome = ingestor.ingest(&body).await?;
    Ok(Json(json!({
        "original_rcpt": outcome.original_rcpt,
        "suppressed": outcome.suppressed,
        "withheld_unverified": outcome.withheld_unverified,
    })))
}

// ---------- DMARC ----------
pub async fn list_dmarc_reports(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let page = s.services()?.dmarc.list_reports(q.p()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "org_name": r.org_name, "report_id": r.report_id, "domain": r.domain,
            "received_at": r.received_at.to_rfc3339(),
            "records": r.records.iter().map(|rec| json!({
                "source_ip": rec.source_ip, "count": rec.count, "disposition": rec.disposition,
                "dkim_result": rec.dkim_result, "spf_result": rec.spf_result,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

pub async fn dmarc_domains(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let domains = s.services()?.dmarc.domains().await?;
    Ok(Json(
        json!({ "data": domains.iter().map(|(d, n)| json!({ "domain": d, "reports": n })).collect::<Vec<_>>() }),
    ))
}
