//! The suppression list: search, lookup, changes by hand, import and export (spec 018).

use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use iris_core::entity::SuppressionEntry;
use iris_core::repo::{NewSuppression, SUPPRESSION_SOURCE_MANUAL};
use iris_core::suppression_import::{export_lines, parse_import};
use iris_core::{check_address, DomainError, DomainResult, Permission, SuppressionFilter};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::deliverability::{id, PageQ};
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

pub const MAX_IMPORT_BYTES: usize = 20 * 1024 * 1024;
const EXPORT_BATCH: i64 = 5_000;
const MAX_TEXT_CHARS: usize = 500;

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

#[derive(Debug, Default, Deserialize)]
pub struct FilterQ {
    #[serde(default)]
    pub search: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub state: String,
}

impl FilterQ {
    fn filter(self) -> DomainResult<SuppressionFilter> {
        let active = match self.state.as_str() {
            "" => None,
            "active" => Some(true),
            "expired" => Some(false),
            _ => return Err(DomainError::validation("state must be active or expired")),
        };
        // No address has a NUL, and the database does not take one.
        if [&self.search, &self.source, &self.reason]
            .iter()
            .any(|text| text.contains('\0'))
        {
            return Err(DomainError::validation("unusable search"));
        }
        Ok(SuppressionFilter {
            search: self.search,
            source: self.source,
            reason: self.reason,
            active,
        })
    }
}

fn entry_json(e: &SuppressionEntry) -> Value {
    json!({
        "id": e.id, "address": e.address, "mailclass": e.mailclass, "reason": e.reason,
        "source": e.source, "expires_at": e.expires_at, "created_at": e.created_at,
        "active": e.expires_at.is_none_or(|t| t > Utc::now()),
    })
}

/// The suppression list, newest first.
#[utoipa::path(get, path = "/api/v1/suppressions",
    params(
        ("search" = Option<String>, Query, description = "Part of the address"),
        ("source" = Option<String>, Query, description = "`manual`, `import`, `log`, `dsn`, `fbl` or `log-import`"),
        ("reason" = Option<String>, Query, description = "Part of the reason"),
        ("state" = Option<String>, Query, description = "`active` or `expired`"),
        ("page" = Option<u32>, Query), ("page_size" = Option<u32>, Query)),
    responses((status = 200, description = "Entries and `meta.total`"),
        (status = 400, description = "Unknown `state`"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn list(
    State(s): State<AppState>,
    u: AuthUser,
    Query(page): Query<PageQ>,
    Query(q): Query<FilterQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let page = s
        .services()?
        .suppression_directory
        .search(&q.filter()?, page.p())
        .await?;
    Ok(Json(json!({
        "data": page.items.iter().map(entry_json).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

#[derive(Debug, Deserialize)]
pub struct LookupQ {
    pub address: String,
}

/// Whether mail to an address is refused, and why.
#[utoipa::path(get, path = "/api/v1/suppressions/lookup",
    params(("address" = String, Query, description = "The whole address")),
    responses((status = 200, description = "`suppressed`; `entries` of all mail classes; \
            `soft_bounces` and `rule_bounces` since the last delivery; and with `mail:read` the `cause` of the \
            first entry and the `recent` results of 7 days"),
        (status = 400, description = "No valid address"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn lookup(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<LookupQ>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let address = check_address(&q.address).map_err(DomainError::validation)?;
    let with_mail = u.require(Permission::MailRead).is_ok();
    let svc = s.services()?;
    let (found, decisions) = tokio::try_join!(
        svc.suppression_directory.lookup(address, with_mail),
        svc.causes.events_for_address(25, Some(address)),
    )?;
    let entries: Vec<_> = found.entries.iter().map(entry_json).collect();
    Ok(Json(json!({ "data": {
        "address": address,
        "suppressed": entries.iter().any(|e| e["active"] == true),
        "entries": entries,
        "cause": found.cause,
        "soft_bounces": found.soft_bounces,
        "rule_bounces": found.rule_bounces,
        "recent": found.recent,
        "mail_visible": with_mail,
        "decisions": decisions,
    } })))
}

#[utoipa::path(post, path = "/api/v1/suppressions",
    request_body(content = Object, description = "`address`; optional `mailclass`, `reason` and \
        `ttl_secs` (0 or none: for ever)"),
    responses((status = 201, description = "Stored; replaces an entry of the same address"),
        (status = 400, description = "No valid address"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn create(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<SuppressionBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    let address = check_address(&b.address).map_err(DomainError::validation)?;
    for text in [&b.mailclass, &b.reason] {
        if text.chars().count() > MAX_TEXT_CHARS || text.contains(char::is_control) {
            return Err(DomainError::validation("mail class or reason is not usable").into());
        }
    }
    let e = svc
        .suppressions
        .upsert(NewSuppression {
            address: address.into(),
            mailclass: b.mailclass,
            reason: if b.reason.is_empty() {
                "manual".into()
            } else {
                b.reason
            },
            source: SUPPRESSION_SOURCE_MANUAL.into(),
            ttl_secs: b.ttl_secs,
        })
        .await?;
    let target = ("suppression", e.id.to_string());
    record_action(svc, &u, "suppression.create", target, true, json!({})).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": { "id": e.id, "address": e.address } })),
    ))
}

#[utoipa::path(delete, path = "/api/v1/suppressions/{id}",
    params(("id" = String, Path)),
    responses((status = 204, description = "Mail to the address is accepted again"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    svc.suppressions.delete(id(&pid)?).await?;
    let target = ("suppression", pid);
    record_action(svc, &u, "suppression.delete", target, true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Default, Deserialize)]
pub struct ImportQ {
    #[serde(default)]
    pub replace: bool,
}

/// Take over a list.
#[utoipa::path(post, path = "/api/v1/suppressions/import",
    params(("replace" = Option<bool>, Query, description = "Also replace entries that last \
        longer or were made by hand")),
    request_body(content = String, content_type = "text/csv", description = "Up to 20 MB and \
        200,000 addresses. The first line names the columns: `address` (or `email`), and \
        optionally `mailclass`, `reason` and `expires_at`. A list of only addresses needs no \
        such line"),
    responses((status = 200, description = "`added`, `unchanged`, `updated`, `refused`, and up \
            to 100 `errors` with `line` and `reason`"),
        (status = 400, description = "No such list; nothing was changed"),
        (status = 403, description = "`suppression:write` is missing"),
        (status = 413, description = "Larger than 20 MB")))]
pub async fn import(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<ImportQ>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    let parsed = tokio::task::spawn_blocking(move || parse_import(&body, Utc::now()))
        .await
        .map_err(|e| DomainError::internal(format!("import: {e}")))??;
    let counts = svc
        .suppression_directory
        .import(parsed.rows, q.replace)
        .await?;
    let numbers = json!({
        "added": counts.added, "updated": counts.updated,
        "unchanged": counts.unchanged + parsed.repeated, "refused": parsed.refused,
    });
    let mut detail = numbers.clone();
    detail["replace"] = q.replace.into();
    let target = ("suppression", "import".to_string());
    record_action(svc, &u, "suppression.import", target, true, detail).await;
    let mut data = numbers;
    data["errors"] = json!(parsed.errors);
    Ok(Json(json!({ "data": data })))
}

/// The list as CSV, which import reads again.
#[utoipa::path(get, path = "/api/v1/suppressions/export",
    params(("search" = Option<String>, Query), ("source" = Option<String>, Query),
        ("reason" = Option<String>, Query), ("state" = Option<String>, Query)),
    responses((status = 200, content_type = "text/csv", description = "All entries that match"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn export(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<FilterQ>,
) -> Result<Response, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let svc = s.services()?;
    let directory = svc.suppression_directory.clone();
    let filter = q.filter()?;
    let count = directory.search(&filter, PageQ::default().p()).await?.total;
    let target = ("suppression", "export".to_string());
    let detail = json!({ "entries": count });
    record_action(svc, &u, "suppression.export", target, true, detail).await;
    // After the last batch the position is `None`.
    let start = Some((None::<Uuid>, true));
    let lines = futures::stream::try_unfold(start, move |position| {
        let (directory, filter) = (directory.clone(), filter.clone());
        async move {
            let Some((after, first)) = position else {
                return Ok::<_, DomainError>(None);
            };
            let entries = directory.export(&filter, after, EXPORT_BATCH).await?;
            let more = entries.len() == EXPORT_BATCH as usize;
            let next = entries.last().filter(|_| more).map(|e| (Some(e.id), false));
            Ok(Some((Bytes::from(export_lines(&entries, first)?), next)))
        }
    });
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"suppressions.csv\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Body::from_stream(lines),
    )
        .into_response())
}
