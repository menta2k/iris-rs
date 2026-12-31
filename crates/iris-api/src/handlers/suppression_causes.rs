//! The policy per cause of failed deliveries (spec 037): whether a cause suppresses, after
//! how many failures within which time, and for how long.

use axum::extract::{Path, State};
use axum::Json;
use iris_core::cause::Cause;
use iris_core::cause_policy::{CauseNumbers, CausePolicy, Mode};
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

/// The numbers cover so many days.
const DAYS: u32 = 7;
const MAX_EVENTS: u32 = 100;

fn policy_json(p: &CausePolicy) -> Value {
    json!({ "mode": p.mode, "threshold": p.threshold, "period_secs": p.period_secs,
            "durations": p.durations, "description": p.describe() })
}

/// Every cause with its policy and what it did.
#[utoipa::path(get, path = "/api/v1/suppression-causes",
    responses((status = 200, description = "Per cause: `cause`, `label`, `can_suppress`, `policy` \
            (`mode`: `off`, `watch` or `on`; `threshold`; `period_secs`; `durations` in seconds, \
            0 is for good; null for a cause that never suppresses) and `numbers` of the last 7 \
            days (`failures`, `suppressed`, `would`: what watching would have suppressed)"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let svc = s.services()?;
    let (policies, numbers) = (svc.causes.list().await?, svc.causes.numbers(DAYS).await?);
    let data: Vec<Value> = Cause::ALL
        .into_iter()
        .map(|cause| {
            let policy = policies.iter().find(|p| p.cause == cause);
            let numbers = numbers
                .iter()
                .find(|(c, _)| *c == cause)
                .map_or_else(CauseNumbers::default, |(_, n)| *n);
            json!({ "cause": cause, "label": cause.label(), "can_suppress": cause.can_suppress(),
                    "policy": policy.map(policy_json), "numbers": numbers })
        })
        .collect();
    Ok(Json(json!({ "data": data, "meta": { "days": DAYS } })))
}

/// What the policies did lately, and what those on watch would have done.
#[utoipa::path(get, path = "/api/v1/suppression-causes/events",
    responses((status = 200, description = "The latest 100: `at`, `cause`, `target` (an address, \
            or `@domain`), `suppressed` (false: only watched), `failures` and `step` (which of \
            the durations)"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn events(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    let events = s.services()?.causes.events(MAX_EVENTS).await?;
    Ok(Json(json!({ "data": events })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CausePolicyBody {
    pub mode: Mode,
    pub threshold: u32,
    #[serde(default)]
    pub period_secs: Option<u32>,
    pub durations: Vec<u32>,
}

/// Set the policy of a cause. The workers follow within seconds; whether failed attempts
/// reach Iris and whether waiting mail is ended changes with Apply config.
#[utoipa::path(put, path = "/api/v1/suppression-causes/{cause}",
    request_body(content = Object, description = "`mode`, `threshold` (1 to 100), `period_secs` \
        (one minute to 30 days; left out when the threshold is 1) and one to three `durations` in \
        seconds (0: for good, only as the last)"),
    responses((status = 200, description = "The cause as in the list"),
        (status = 400, description = "Unusable, or a cause that never suppresses"),
        (status = 404, description = "No such cause"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn update(
    State(s): State<AppState>,
    u: AuthUser,
    Path(name): Path<String>,
    Json(b): Json<CausePolicyBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let cause = Cause::parse(&name).ok_or_else(|| DomainError::not_found("no such cause"))?;
    let svc = s.services()?;
    let new = CausePolicy {
        cause,
        mode: b.mode,
        threshold: b.threshold,
        period_secs: b.period_secs,
        durations: b.durations,
    }
    .checked()?;
    let stored = svc.causes.set(new).await?;
    let detail = policy_json(&stored);
    let target = ("cause_policy", name);
    record_action(svc, &u, "cause_policy.update", target, true, detail.clone()).await;
    Ok(Json(json!({ "data": {
        "cause": cause, "label": cause.label(), "can_suppress": true, "policy": detail,
    } })))
}
