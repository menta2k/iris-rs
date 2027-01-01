//! Warm-up of sending addresses (spec 016).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use iris_core::analytics::{Dimension, StatsFilter};
use iris_core::entity::{Vmta, VmtaGroup};
use iris_core::warmup::{propose_plan, resumed, RateLimits, WarmupSettings, WarmupStep};
use iris_core::{DomainError, ErrorKind, Permission, WarmupSchedule, WarmupSource, WarmupStatus};
use iris_workers::applied_warmups;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::outbound::id;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const EVENTS: i64 = 200;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarmupBody {
    pub vmta_id: Option<String>,
    /// Messages of each day.
    pub plan: Option<Vec<i32>>,
    pub auto_resume: Option<bool>,
    pub max_bounce_rate: Option<f64>,
    pub max_deferral_rate: Option<f64>,
    pub max_complaint_rate: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct WarmupPlanBody {
    /// Messages of the last day.
    pub target: i32,
    pub days: usize,
}

impl WarmupBody {
    /// What is not given stays as in `before`.
    fn settings(self, before: Option<&WarmupSchedule>) -> Result<WarmupSettings, DomainError> {
        let vmta_id = match self.vmta_id {
            Some(v) => Some(id(&v)?),
            None => before.and_then(|b| b.vmta_id),
        };
        let old = before.map(|b| b.limits).unwrap_or_default();
        WarmupSettings {
            vmta_id: vmta_id.ok_or_else(|| DomainError::validation("vmta_id is missing"))?,
            plan: self
                .plan
                .or_else(|| before.map(|b| b.plan.clone()))
                .unwrap_or_default(),
            auto_resume: self
                .auto_resume
                .unwrap_or_else(|| before.is_some_and(|b| b.auto_resume)),
            limits: RateLimits {
                max_bounce_rate: self.max_bounce_rate.unwrap_or(old.max_bounce_rate),
                max_deferral_rate: self.max_deferral_rate.unwrap_or(old.max_deferral_rate),
                max_complaint_rate: self.max_complaint_rate.unwrap_or(old.max_complaint_rate),
            },
        }
        .checked()
    }
}

/// The VMTAs whose warm-up the published configuration has.
pub(super) async fn applied(svc: &Services) -> Result<Vec<WarmupSource>, DomainError> {
    let snapshot = svc.policy.active_snapshot().await?.unwrap_or_default();
    Ok(applied_warmups(&snapshot))
}

/// With the present address of the VMTA.
fn in_force(w: &WarmupSchedule, applied: &[WarmupSource]) -> bool {
    applied
        .iter()
        .any(|a| Some(a.id) == w.vmta_id && Some(&a.ip) == w.ip.as_ref())
}

/// Why a running warm-up does not limit anything yet.
async fn waits_for(
    svc: &Services,
    w: &WarmupSchedule,
    applied: &[WarmupSource],
) -> Result<Option<&'static str>, DomainError> {
    if !w.status.limits() || in_force(w, applied) {
        return Ok(None);
    }
    if svc.policy.shaping_enabled() {
        return Ok(Some("shaping"));
    }
    let vmtas = svc.outbound.list_vmtas().await?;
    let on = vmtas.iter().any(|v| Some(v.id) == w.vmta_id && v.enabled);
    Ok(Some(if on { "apply" } else { "vmta" }))
}

async fn answer(svc: &Services, w: &WarmupSchedule) -> Result<Value, DomainError> {
    let applied = applied(svc).await?;
    Ok(view(w, &applied, waits_for(svc, w, &applied).await?))
}

fn view(w: &WarmupSchedule, applied: &[WarmupSource], waits_for: Option<&str>) -> Value {
    let mut view = json!(w);
    view["daily_limit"] = json!(w.daily_limit());
    view["days"] = json!(w.plan.len());
    view["waits_for"] = json!(waits_for);
    view["applied"] = json!(in_force(w, applied));
    view["updated_at"] = json!(w.updated_at);
    view
}

async fn found(svc: &Services, text: &str) -> Result<WarmupSchedule, DomainError> {
    let schedule = svc.warmups.get(id(text)?).await?;
    schedule.ok_or_else(|| DomainError::not_found("there is no such warm-up"))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ScheduleExpectation {
    /// Revision from the schedule response. Omit for clients that do not use a precondition.
    pub expected_updated_at: Option<DateTime<Utc>>,
    /// The VMTA in the response. With a revision, omit this for an unassigned schedule.
    pub expected_vmta_id: Option<Uuid>,
}

impl ScheduleExpectation {
    fn check(&self, before: &WarmupSchedule) -> Result<(), DomainError> {
        match self.expected_updated_at {
            Some(revision)
                if revision != before.updated_at || self.expected_vmta_id != before.vmta_id =>
            {
                Err(DomainError::conflict(
                    "the warm-up changed; refresh it and try again",
                ))
            }
            None if self.expected_vmta_id.is_some() => Err(DomainError::validation(
                "expected_vmta_id requires expected_updated_at",
            )),
            _ => Ok(()),
        }
    }
}

async fn audited(svc: &Services, u: &AuthUser, action: &str, w: &WarmupSchedule) {
    let detail = json!({ "vmta": w.vmta_name, "plan": w.plan, "day": w.stage + 1 });
    let id = w.id.to_string();
    record_action(svc, u, action, ("warmup", id), true, detail).await;
}

#[utoipa::path(get, path = "/api/v1/warmup-schedules", responses(
    (status = 200, description = "All warm-ups. `stage` counts from 0; `daily_limit` is the number \
        of that day; `applied`: the active configuration has it, else `waits_for` says what a running one \
        waits for (`apply`, `vmta`: it is off, `shaping`). Those of earlier versions have no \
        `plan` and no effect until they get one and are started"),
    (status = 403, description = "`vmta:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let (schedules, applied) = (svc.warmups.list().await?, applied(svc).await?);
    let mut data = vec![];
    for w in &schedules {
        data.push(view(w, &applied, waits_for(svc, w, &applied).await?));
    }
    Ok(Json(json!({ "data": data })))
}

#[utoipa::path(post, path = "/api/v1/warmup-schedules",
    request_body(content = Object, description = "`vmta_id`, `plan` (1 to 90 daily numbers that do \
        not fall), `auto_resume`, `max_bounce_rate`, `max_deferral_rate`, `max_complaint_rate` \
        (more than 0, at most 1)"),
    responses(
        (status = 201, description = "A draft. It has no effect until it is started"),
        (status = 400, description = "Says what is not allowed"),
        (status = 403, description = "`vmta:write` is missing"),
        (status = 409, description = "The VMTA has a warm-up that is not completed"),
    ))]
pub async fn create(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<WarmupBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let w = svc.warmups.create(&b.settings(None)?, &u.0.email).await?;
    audited(svc, &u, "warmup.create", &w).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": answer(svc, &w).await? })),
    ))
}

#[utoipa::path(patch, path = "/api/v1/warmup-schedules/{id}", params(ScheduleExpectation),
    request_body(content = Object, description = "As for creating; what is missing stays"),
    responses(
        (status = 200, description = "Changed. A new number for the current day is in force within \
            minutes"),
        (status = 400, description = "Says what is not allowed"),
        (status = 403, description = "`vmta:write` is missing"),
        (status = 404, description = "No such warm-up"),
        (status = 409, description = "It is completed, or was changed in the meantime"),
    ))]
pub async fn update(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(expected): Query<ScheduleExpectation>,
    Json(b): Json<WarmupBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let before = found(svc, &pid).await?;
    expected.check(&before)?;
    let new = b.settings(Some(&before))?;
    if before.status == WarmupStatus::Completed {
        return Err(DomainError::conflict("this warm-up is completed; create a new one").into());
    }
    if before.status.limits() && Some(new.vmta_id) != before.vmta_id {
        return Err(DomainError::validation("a running warm-up stays with its VMTA").into());
    }
    if usize::try_from(before.stage).unwrap_or_default() >= new.plan.len() {
        let text = format!("the plan must have at least {} days", before.stage + 1);
        return Err(DomainError::validation(text).into());
    }
    let w = svc.warmups.change(&before, &new, &u.0.email).await?;
    audited(svc, &u, "warmup.update", &w).await;
    Ok(Json(json!({ "data": answer(svc, &w).await? })))
}

#[utoipa::path(delete, path = "/api/v1/warmup-schedules/{id}", params(ScheduleExpectation), responses(
    (status = 204, description = "Deleted. A running one does not limit mail any more"),
    (status = 403, description = "`vmta:write` is missing"),
    (status = 404, description = "No such warm-up"),
    (status = 409, description = "The schedule changed after it was read"),
))]
pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(expected): Query<ScheduleExpectation>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let w = found(svc, &pid).await?;
    expected.check(&w)?;
    svc.warmups
        .delete(w.id, expected.expected_updated_at, w.vmta_id)
        .await?;
    audited(svc, &u, "warmup.delete", &w).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether mail has nowhere else to go when the day's number is reached.
fn is_only_source(vmta: Uuid, groups: &[VmtaGroup], vmtas: &[Vmta], warming: &[Uuid]) -> bool {
    let free = |id: Uuid| {
        !warming.contains(&id) && vmtas.iter().any(|v| v.id == id && v.enabled && id != vmta)
    };
    groups
        .iter()
        .filter(|g| g.enabled && g.members.iter().any(|m| m.vmta_id == vmta))
        .any(|g| !g.members.iter().any(|m| free(m.vmta_id)))
}

/// What an operator should know when starting.
async fn warnings(svc: &Services, w: &WarmupSchedule) -> Result<Vec<Value>, DomainError> {
    let vmta = w.vmta_id.unwrap_or_default();
    let (groups, vmtas) = (
        svc.outbound.list_vmta_groups().await?,
        svc.outbound.list_vmtas().await?,
    );
    let schedules = svc.warmups.list().await?;
    let warming: Vec<Uuid> = schedules
        .iter()
        .filter(|s| s.status.limits())
        .filter_map(|s| s.vmta_id)
        .collect();
    let mut warnings = vec![];
    if is_only_source(vmta, &groups, &vmtas, &warming) {
        warnings.push(json!({ "code": "ONLY_SOURCE_IN_GROUP", "message":
            "A group has no other VMTA without a warm-up. Mail over the day's number waits." }));
    }
    let name = vmtas.iter().find(|v| v.id == vmta).map(|v| v.name.as_str());
    let rules = svc.outbound.list_routing_rules().await?;
    let direct = |r: &&iris_core::entity::RoutingRule| {
        r.enabled
            && Some(r.egress_pool.as_str()) == name
            && !groups.iter().any(|g| g.name == r.egress_pool)
    };
    let default = svc.outbound.default_route().await?;
    let only = default.is_some_and(|r| !r.is_group && r.id == vmta);
    if only || rules.iter().any(|r| direct(&r)) {
        warnings.push(json!({ "code": "ONLY_SOURCE_IN_RULE", "message":
            "A routing rule or the default route sends only through this VMTA. Mail over the day's number waits." }));
    }
    let nodes = match &svc.node_registry {
        Some(registry) => registry.list().await?.len(),
        None => 1,
    };
    if nodes > 1 && !svc.policy.limits_shared().await? {
        warnings.push(json!({ "code": "SPLIT_BETWEEN_NODES", "message": format!(
            "Each of the {nodes} nodes may send only its part, 1/{nodes} of the day's number. If mail \
             does not arrive at all nodes evenly, turn on shared sending limits under Operations.") }));
    }
    let health = svc.ip_health.list().await?;
    if health
        .iter()
        .any(|h| Some(&h.ip) == w.ip.as_ref() && !h.listed_on.is_empty())
    {
        warnings.push(json!({ "code": "LISTED", "message":
            "A blocklist has this address. The warm-up will pause as soon as it is applied." }));
    }
    if !in_force(w, &applied(svc).await?) {
        warnings.push(json!({ "code": "NEEDS_APPLY", "message":
            "Mail is not limited until the configuration is applied. The first day begins then." }));
    }
    Ok(warnings)
}

/// Stores a change of state by a person.
async fn go(
    svc: &Services,
    u: &AuthUser,
    before: &WarmupSchedule,
    next: WarmupSchedule,
    kind: &'static str,
    action: &str,
) -> Result<WarmupSchedule, DomainError> {
    let step = WarmupStep {
        next,
        event: Some((kind, String::new())),
    };
    let revision = svc
        .warmups
        .advance(before, &step, Some(&u.0.email))
        .await?
        .ok_or_else(|| {
            DomainError::conflict("the warm-up was changed in the meantime; load it again")
        })?;
    let next = WarmupSchedule {
        updated_at: revision,
        ..step.next
    };
    audited(svc, u, action, &next).await;
    Ok(next)
}

fn must_be(w: &WarmupSchedule, status: WarmupStatus) -> Result<(), DomainError> {
    if w.status == status {
        return Ok(());
    }
    Err(DomainError::conflict(format!(
        "the warm-up is {}, not {}",
        w.status.as_str(),
        status.as_str()
    )))
}

#[utoipa::path(post, path = "/api/v1/warmup-schedules/{id}/start", params(ScheduleExpectation), responses(
    (status = 200, description = "Started. `warnings` have a `code` (`ONLY_SOURCE_IN_GROUP`, \
        `ONLY_SOURCE_IN_RULE`, \
        `SPLIT_BETWEEN_NODES`, `LISTED`, `NEEDS_APPLY`) and a `message`"),
    (status = 400, description = "It has no plan, or its VMTA is off"),
    (status = 403, description = "`vmta:write` is missing"),
    (status = 404, description = "No such warm-up"),
    (status = 409, description = "It is not a draft, or `SHAPING_ACTIVE`: traffic shaping \
        automation decides about limits"),
))]
pub async fn start(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(expected): Query<ScheduleExpectation>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let before = found(svc, &pid).await?;
    expected.check(&before)?;
    must_be(&before, WarmupStatus::Draft)?;
    WarmupBody::default().settings(Some(&before))?;
    let vmtas = svc.outbound.list_vmtas().await?;
    if !vmtas
        .iter()
        .any(|v| Some(v.id) == before.vmta_id && v.enabled)
    {
        return Err(DomainError::validation("its VMTA is off").into());
    }
    if svc.policy.shaping_enabled() {
        return Err(DomainError::new(
            ErrorKind::Conflict,
            "SHAPING_ACTIVE",
            "traffic shaping automation is on and decides about limits; warm-ups cannot be used \
             together with it",
        )
        .into());
    }
    let next = WarmupSchedule {
        status: WarmupStatus::Active,
        stage: 0,
        stage_since: None,
        warmed_ip: before.ip.clone(),
        ..before.clone()
    };
    let w = go(svc, &u, &before, next, "started", "warmup.start").await?;
    let warnings = warnings(svc, &w).await?;
    let data = answer(svc, &w).await?;
    Ok(Json(json!({ "data": data, "warnings": warnings })))
}

#[utoipa::path(post, path = "/api/v1/warmup-schedules/{id}/pause", params(ScheduleExpectation), responses(
    (status = 200, description = "Paused by a person: the number of the current day stays in force, and it does \
        not go on by itself, also if Iris had paused it"),
    (status = 403, description = "`vmta:write` is missing"),
    (status = 404, description = "No such warm-up"),
    (status = 409, description = "It is not active or paused by Iris"),
))]
pub async fn pause(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(expected): Query<ScheduleExpectation>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let before = found(svc, &pid).await?;
    expected.check(&before)?;
    if !before.paused_by_iris {
        must_be(&before, WarmupStatus::Active)?;
    }
    let next = WarmupSchedule {
        status: WarmupStatus::Paused,
        paused_by_iris: false,
        good_since: None,
        ..before.clone()
    };
    let w = go(svc, &u, &before, next, "paused", "warmup.pause").await?;
    Ok(Json(json!({ "data": answer(svc, &w).await? })))
}

#[utoipa::path(post, path = "/api/v1/warmup-schedules/{id}/resume", params(ScheduleExpectation), responses(
    (status = 200, description = "Goes on with the current day. What was bad until now does not \
        pause it again"),
    (status = 403, description = "`vmta:write` is missing"),
    (status = 404, description = "No such warm-up"),
    (status = 409, description = "It is not paused"),
))]
pub async fn resume(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(expected): Query<ScheduleExpectation>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let before = found(svc, &pid).await?;
    expected.check(&before)?;
    must_be(&before, WarmupStatus::Paused)?;
    let now = Utc::now();
    let next = resumed(&before, Some(now), now);
    let w = go(svc, &u, &before, next, "resumed", "warmup.resume").await?;
    Ok(Json(json!({ "data": answer(svc, &w).await? })))
}

#[utoipa::path(get, path = "/api/v1/warmup-schedules/{id}/events", responses(
    (status = 200, description = "The latest 200 changes, newest first. Without `actor`, Iris did it"),
    (status = 403, description = "`vmta:read` is missing"),
    (status = 404, description = "No such warm-up"),
))]
pub async fn events(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let w = found(svc, &pid).await?;
    let events = svc.warmups.events(w.id, EVENTS).await?;
    Ok(Json(json!({ "data": events })))
}

#[utoipa::path(post, path = "/api/v1/warmup-schedules/plan",
    request_body(content = Object, description = "`target`: messages of the last day; `days`: 1 to 90"),
    responses(
        (status = 200, description = "`plan`: starts with 50 and grows by the same factor every day. \
            Nothing is stored"),
        (status = 400, description = "Out of range"),
        (status = 403, description = "`vmta:read` is missing"),
    ))]
pub async fn plan(
    State(_s): State<AppState>,
    u: AuthUser,
    Json(b): Json<WarmupPlanBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let plan = propose_plan(b.target, b.days)?;
    Ok(Json(json!({ "data": { "plan": plan } })))
}

/// Attempts since the start of the day. The statistics have full hours.
async fn sent_today(
    svc: &Services,
    w: &WarmupSchedule,
    applied: &[WarmupSource],
) -> Result<Option<i64>, DomainError> {
    // Mail is counted under the name that is applied.
    let applied = applied.iter().find(|a| Some(a.id) == w.vmta_id);
    let name = applied.map(|a| &a.name).or(w.vmta_name.as_ref());
    let since: Option<DateTime<Utc>> = w.stage_since.filter(|_| w.status.limits());
    let (Some(since), Some(name)) = (since, name) else {
        return Ok(None);
    };
    // A paused day can last longer.
    let since = since.max(Utc::now() - Duration::days(1));
    let filter = StatsFilter {
        source: Some(name.clone()),
        ..StatsFilter::default()
    };
    let table = svc
        .analytics
        .table(Dimension::Source, since, &filter)
        .await?;
    let sent = table.groups.iter().map(|g| {
        let c = &g.counts;
        c.delivered + c.bounced + c.deferred
    });
    Ok(Some(sent.sum()))
}

#[utoipa::path(get, path = "/api/v1/warmup/stats", responses(
    (status = 200, description = "Per warm-up `id`, `status`, `stage`, `daily_limit` and \
        `sent_today`: attempts of the current day, by full hours, or null if no day is going on"),
    (status = 403, description = "`vmta:read` is missing"),
))]
pub async fn stats(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let (mut data, applied) = (vec![], applied(svc).await?);
    for w in svc.warmups.list().await? {
        data.push(json!({
            "id": w.id, "status": w.status, "stage": w.stage, "daily_limit": w.daily_limit(),
            "sent_today": sent_today(svc, &w, &applied).await?,
        }));
    }
    Ok(Json(json!({ "data": data })))
}
