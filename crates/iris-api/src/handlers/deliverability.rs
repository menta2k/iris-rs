//! Deliverability endpoints (US4): DKIM, suppressions, TLS policy, bounce rules
//! with DSN, feedback loops with reports, and DMARC reports. DKIM keys are
//! generated server-side and the private key is encrypted at rest.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::dkim_rotation::{dkim_record_value, is_valid_selector};
use iris_core::model::Pagination;
use iris_core::repo::NewDkimDomain;
use iris_core::{is_valid_domain, DomainError, Permission};
use iris_secrets::{generate_dkim_key, import_dkim_key, GeneratedDkimKey};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::domains::rotation_json;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::pagination::AdminQuery;
use crate::state::AppState;

pub(super) fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

#[derive(Debug, Default, Deserialize)]
pub struct PageQ {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
}
impl PageQ {
    pub(super) fn p(&self) -> Pagination {
        Pagination {
            page: self.page.unwrap_or(1),
            page_size: self.page_size.unwrap_or(50),
        }
    }
}

// ---------- DKIM ----------
// Without `Debug`: it has a private key.
#[allow(missing_debug_implementations)]
#[derive(Deserialize)]
pub struct DkimBody {
    pub domain: String,
    #[serde(default = "default_selector")]
    pub selector: String,
    /// To import; without it, a key is generated.
    #[serde(default)]
    pub private_key: Option<String>,
}

/// The key to use, and whether it was imported.
pub(super) fn new_key(private: Option<&str>) -> Result<(GeneratedDkimKey, bool), DomainError> {
    match private.filter(|k| !k.trim().is_empty()) {
        Some(pem) => Ok((import_dkim_key(pem)?, true)),
        None => Ok((generate_dkim_key()?, false)),
    }
}

fn default_selector() -> String {
    "default".into()
}

pub async fn list_dkim(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let svc = s.services()?;
    let (items, rotations) = (svc.dkim.list().await?, svc.dkim_rotations.list().await?);
    Ok(Json(json!({ "data": items.iter().map(|d| json!({
        "id": d.id, "domain": d.domain, "selector": d.selector,
        "public_key": d.public_key, "enabled": d.enabled,
        "txt_record": dkim_record_value(&d.public_key),
        "rotation": rotations.iter().find(|r| r.domain_id == d.id).map(rotation_json),
    })).collect::<Vec<_>>() })))
}

pub async fn create_dkim(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DkimBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::DkimWrite)?;
    let svc = s.services()?;
    // Both become part of a file name.
    if !is_valid_domain(&b.domain) {
        return Err(DomainError::validation("the domain is not valid").into());
    }
    if !is_valid_selector(&b.selector) {
        return Err(DomainError::validation("the selector is not valid").into());
    }
    // The private key is encrypted at rest (spec FR-028/FR-046).
    let (key, imported) = new_key(b.private_key.as_deref())?;
    let txt_record = key.txt_record();
    let enc = svc.auth.cipher().encrypt_str(&key.private_pem)?;
    let d = svc
        .dkim
        .create(NewDkimDomain {
            domain: b.domain.trim().trim_end_matches('.').to_string(),
            selector: b.selector,
            private_key_enc: enc,
            public_key: key.public_b64,
        })
        .await?;
    let target = ("dkim_domain", d.domain.clone());
    let detail = json!({ "selector": d.selector, "imported": imported });
    record_action(svc, &u, "dkim.create", target, true, detail).await;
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
    let svc = s.services()?;
    let d = svc.dkim.set_enabled(id(&pid)?, b.enabled).await?;
    let target = ("dkim_domain", d.domain.clone());
    let detail = json!({ "enabled": d.enabled });
    record_action(svc, &u, "dkim.update", target, true, detail).await;
    Ok(Json(
        json!({ "data": { "id": d.id, "enabled": d.enabled } }),
    ))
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

// ---------- Bounce messages ----------
pub async fn list_dsn(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AdminQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let page = s.services()?.dsn.search_dsn(q.search()).await?;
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
    std::sync::Arc::new(
        iris_workers::SettingsProvider::new(svc.global_settings.clone())
            .with_rules(svc.bounces.clone())
            .with_causes(svc.causes.clone()),
    )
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
    Query(q): Query<AdminQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let filter = iris_core::MailRecordFilter {
        kind: Some("Bounce".into()),
        ..Default::default()
    };
    let page = s.services()?.mail.search(filter, q.search()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "recipient": r.recipient, "domain": r.domain,
            "classification": r.classification, "response": r.response, "cause": r.cause,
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
    Query(q): Query<AdminQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let page = s.services()?.feedback.search_reports(q.search()).await?;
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
    .with_keys(svc.return_address_keys.clone());
    let outcome = ingestor.ingest(&body).await?;
    Ok(Json(json!({
        "original_rcpt": outcome.original_rcpt,
        "suppressed": outcome.suppressed,
        "withheld_unverified": outcome.withheld_unverified,
    })))
}

// ---------- DMARC ----------
#[derive(Debug, Deserialize)]
pub struct DmarcQuery {
    page: Option<u32>,
    page_size: Option<u32>,
    q: Option<String>,
    domain: Option<String>,
}

pub async fn list_dmarc_reports(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<DmarcQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let domain = q
        .domain
        .as_deref()
        .map(iris_core::onboarding::normalise_domain)
        .transpose()?;
    let search = AdminQuery {
        page: q.page,
        page_size: q.page_size,
        q: q.q,
    }
    .search();
    let page = s
        .services()?
        .dmarc
        .search_reports_in_domain(search, domain.as_deref())
        .await?;
    Ok(Json(json!({
        "data": page.items.iter().map(|r| json!({
            "id": r.id, "org_name": r.org_name, "report_id": r.report_id, "domain": r.domain,
            "received_at": r.received_at.to_rfc3339(),
            "date_begin": r.date_begin.map(|d| d.to_rfc3339()),
            "date_end": r.date_end.map(|d| d.to_rfc3339()),
            "policy_p": r.policy_p, "policy_pct": r.policy_pct,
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

/// The longest period the statistics count back, and the longest reporter name.
const MAX_STATS_DAYS: u32 = 3_650;
const MAX_REPORTER_CHARS: usize = 255;

#[derive(Debug, Deserialize)]
pub struct DmarcStatsQuery {
    domain: Option<String>,
    reporter: Option<String>,
    /// Only reports whose period began in the last so many days.
    days: Option<u32>,
}

/// `GET /dmarc/stats`: the reports counted together. See `iris_core::dmarc_stats`.
pub async fn dmarc_stats(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<DmarcStatsQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let given = |text: Option<String>| text.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let domain = given(q.domain)
        .map(|d| iris_core::onboarding::normalise_domain(&d))
        .transpose()?;
    let reporter = given(q.reporter);
    if reporter
        .as_ref()
        .is_some_and(|r| r.chars().count() > MAX_REPORTER_CHARS)
    {
        return Err(DomainError::validation("the reporter name is too long").into());
    }
    if q.days.is_some_and(|d| d == 0 || d > MAX_STATS_DAYS) {
        let text = format!("days must be between 1 and {MAX_STATS_DAYS}");
        return Err(DomainError::validation(text).into());
    }
    let from = q
        .days
        .map(|d| chrono::Utc::now() - chrono::Duration::days(i64::from(d)));
    let filter = iris_core::dmarc_stats::DmarcFilter {
        domain,
        reporter,
        from,
    };
    let stats = s.services()?.dmarc.stats(&filter).await?;
    Ok(Json(json!({ "data": stats })))
}
