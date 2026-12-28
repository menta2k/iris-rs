//! Health of the sending domains, and replacing their DKIM keys (spec 018 US4/US5).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use iris_core::dkim_rotation::{
    dkim_record_name, dkim_record_value, is_valid_selector, DkimRotation, RotationState,
};
use iris_core::entity::DkimDomain;
use iris_core::{DomainError, DomainResult, ErrorKind, Permission};
use iris_workers::old_key_users;
use serde::Deserialize;
use serde_json::{json, Value};

use super::deliverability::{id, new_key};
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const SHOWN_CHANGES: i64 = 50;

pub(super) fn rotation_json(r: &DkimRotation) -> Value {
    let pending = r.state == RotationState::Pending;
    json!({
        "state": r.state, "selector": r.selector, "old_selector": r.old_selector,
        "created_at": r.created_at, "switched_at": r.switched_at,
        "removable_at": r.removable_at(),
        // To publish.
        "record": pending.then(|| record(r)),
        // To remove, once retired.
        "old_record_name": r.old_selector.as_ref().map(|s| dkim_record_name(s, &r.domain)),
    })
}

fn record(r: &DkimRotation) -> Value {
    json!({
        "name": dkim_record_name(&r.selector, &r.domain),
        "value": dkim_record_value(&r.public_key),
    })
}

/// All sending domains with the results of their last check.
#[utoipa::path(get, path = "/api/v1/domains/health",
    responses((status = 200, description = "Per domain `status` (`ok`, `warning`, `failing` or \
            `unknown`), `results` with `check`, `status`, `detail`, `advice` and the `expected` \
            record, `checked_at` (null: not yet), `changed_at`, and the key `rotation`"),
        (status = 403, description = "`dkim:read` is missing")))]
pub async fn health(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let svc = s.services()?;
    let (domains, checked, rotations) = tokio::try_join!(
        svc.dkim.list(),
        svc.domain_health.list(),
        svc.dkim_rotations.list(),
    )?;
    let data: Vec<_> = domains
        .iter()
        .filter(|d| d.enabled)
        .map(|d| {
            let known = checked
                .iter()
                .find(|h| h.domain.eq_ignore_ascii_case(&d.domain));
            json!({
                "id": d.id, "domain": d.domain, "selector": d.selector,
                "status": known.map_or("unknown", |h| h.status.as_str()),
                "results": known.map(|h| &h.results[..]).unwrap_or_default(),
                "checked_at": known.map(|h| h.checked_at),
                "changed_at": known.map(|h| h.changed_at),
                "rotation": rotations.iter().find(|r| r.domain_id == d.id).map(rotation_json),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data })))
}

/// Check a sending domain now.
#[utoipa::path(post, path = "/api/v1/domains/{domain}/check",
    params(("domain" = String, Path)),
    responses((status = 200, description = "The results"),
        (status = 404, description = "No sending domain with DKIM"),
        (status = 403, description = "`dkim:write` is missing")))]
pub async fn check(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimWrite)?;
    let health = s.services()?.domain_checker.check(&domain).await?;
    Ok(Json(json!({ "data": health })))
}

/// What changed about a domain, newest first.
#[utoipa::path(get, path = "/api/v1/domains/{domain}/health/changes",
    params(("domain" = String, Path)),
    responses((status = 200, description = "Up to 50 changes with `at`, `from_status`, \
            `to_status` and `detail`"),
        (status = 403, description = "`dkim:read` is missing")))]
pub async fn changes(
    State(s): State<AppState>,
    u: AuthUser,
    Path(domain): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    let changes = s
        .services()?
        .domain_health
        .changes(&domain.to_lowercase(), SHOWN_CHANGES)
        .await?;
    Ok(Json(json!({ "data": changes })))
}

async fn signer(svc: &Services, pid: &str) -> DomainResult<DkimDomain> {
    let pid = id(pid)?;
    let all = svc.dkim.list().await?;
    all.into_iter()
        .find(|d| d.id == pid)
        .ok_or_else(|| DomainError::not_found("dkim domain not found"))
}

async fn rotation(svc: &Services, domain: &DkimDomain) -> DomainResult<DkimRotation> {
    let all = svc.dkim_rotations.list().await?;
    all.into_iter()
        .find(|r| r.domain_id == domain.id)
        .ok_or_else(|| DomainError::not_found("the key of this domain is not being replaced"))
}

// Without `Debug`: it has a private key.
#[allow(missing_debug_implementations)]
#[derive(Default, Deserialize)]
pub struct RotationBody {
    #[serde(default)]
    pub selector: Option<String>,
    /// To import; without it, a key is generated.
    #[serde(default)]
    pub private_key: Option<String>,
}

/// Make or import a new key. It is not used before [`switch`].
#[utoipa::path(post, path = "/api/v1/dkim-domains/{id}/rotation",
    params(("id" = String, Path)),
    request_body(content = Object, description = "Optional `selector`, by default one with \
        today's date; optional `private_key` to import (RSA, PEM)"),
    responses((status = 201, description = "`record` to publish"),
        (status = 400, description = "Unusable selector or key"),
        (status = 409, description = "The key is being replaced already"),
        (status = 403, description = "`dkim:write` is missing")))]
pub async fn start(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<RotationBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::DkimWrite)?;
    let svc = s.services()?;
    let domain = signer(svc, &pid).await?;
    let selector = match b.selector.map(|s| s.trim().to_string()) {
        Some(s) if !s.is_empty() => s,
        _ => {
            let today = Utc::now().format("s%Y%m%d").to_string();
            let taken = domain.selector.starts_with(&today);
            if taken {
                format!("{today}{}", Utc::now().format("%H%M%S"))
            } else {
                today
            }
        }
    };
    if !is_valid_selector(&selector) {
        return Err(DomainError::validation("the selector is not valid").into());
    }
    let (key, imported) = new_key(b.private_key.as_deref())?;
    let private = svc.auth.cipher().encrypt_str(&key.private_pem)?;
    svc.dkim_rotations
        .start(domain.id, &selector, &private, &key.public_b64)
        .await?;
    let target = ("dkim_domain", domain.domain.clone());
    let detail = json!({ "selector": selector, "imported": imported });
    record_action(svc, &u, "dkim.rotation_start", target, true, detail).await;
    let made = rotation(svc, &domain).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": rotation_json(&made) })),
    ))
}

/// Use the new key from the next apply on, if the DNS has it.
#[utoipa::path(post, path = "/api/v1/dkim-domains/{id}/rotation/switch",
    params(("id" = String, Path)),
    responses((status = 200, description = "Switched. Apply the configuration to sign with it"),
        (status = 409, description = "`NOT_PUBLISHED` with the `record` to publish and what was \
            `seen` instead"),
        (status = 503, description = "The DNS did not answer"),
        (status = 403, description = "`dkim:write` is missing")))]
pub async fn switch(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimWrite)?;
    let svc = s.services()?;
    let domain = signer(svc, &pid).await?;
    let waiting = rotation(svc, &domain).await?;
    if waiting.state != RotationState::Pending {
        return Err(DomainError::conflict("the new key is in use already").into());
    }
    let seen = svc
        .domain_checker
        .published(&waiting.selector, &waiting.domain, &waiting.public_key)
        .await?;
    if let Err(seen) = seen {
        let text = "the new key is not published yet; it can take a while until the DNS shows it";
        return Err(DomainError::new(ErrorKind::Conflict, "NOT_PUBLISHED", text)
            .with_details(json!({ "record": record(&waiting), "seen": seen }))
            .into());
    }
    svc.dkim_rotations
        .switch(domain.id, &waiting.selector, &waiting.public_key)
        .await?;
    let target = ("dkim_domain", domain.domain.clone());
    let detail = json!({ "from": domain.selector, "to": waiting.selector });
    record_action(svc, &u, "dkim.rotation_switch", target, true, detail).await;
    let now = rotation(svc, &domain).await?;
    Ok(Json(json!({ "data": rotation_json(&now) })))
}

/// Discard a key that is not used yet, delete the old one early, or forget a finished
/// rotation.
#[utoipa::path(delete, path = "/api/v1/dkim-domains/{id}/rotation",
    params(("id" = String, Path)),
    responses((status = 204, description = "Done"),
        (status = 409, description = "Mail is still signed with the old key; apply first"),
        (status = 403, description = "`dkim:write` is missing")))]
pub async fn end(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::DkimWrite)?;
    let svc = s.services()?;
    let domain = signer(svc, &pid).await?;
    let current = rotation(svc, &domain).await?;
    if current.state == RotationState::Switched {
        let policy = svc.policy.applied().await?.content;
        let users = old_key_users(svc.dkim_rotations.as_ref(), &current, &policy).await?;
        if !users.is_empty() {
            let text = format!(
                "mail is still signed with the old key by {}; apply the configuration first",
                users.join(", ")
            );
            return Err(DomainError::conflict(text).into());
        }
        svc.dkim_rotations.retire(domain.id).await?;
    } else {
        svc.dkim_rotations.remove(domain.id).await?;
    }
    let target = ("dkim_domain", domain.domain.clone());
    let detail = json!({ "state": current.state });
    record_action(svc, &u, "dkim.rotation_end", target, true, detail).await;
    Ok(StatusCode::NO_CONTENT)
}
