//! Alert rules, incidents and silences (spec 015).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use iris_core::alert::{
    checked_text, AlertKind, AlertRule, AlertRuleSettings, IncidentState, NewSilence, Params,
    Severity, MAX_NOTE_CHARS,
};
use iris_core::{DomainError, DomainResult, IncidentFilter, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::bounce_rules::given;
use super::deliverability::id;
use super::integrations;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const PER_PAGE: i64 = 50;
const MAX_PAGE: i64 = 10_000;
/// What happened so long before an incident is shown with it.
const CONTEXT_HOURS: i64 = 24;

/// Creating: `name` and `kind` are needed. Changing: what is left out stays, and the kind
/// cannot be changed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRuleBody {
    pub name: Option<String>,
    pub kind: Option<AlertKind>,
    pub params: Option<Params>,
    pub severity: Option<Severity>,
    pub for_secs: Option<i32>,
    /// `null`: no reminders.
    #[serde(default, deserialize_with = "given")]
    pub repeat_secs: Option<Option<i32>>,
    pub channels: Option<Vec<Uuid>>,
    pub enabled: Option<bool>,
}

impl AlertRuleBody {
    fn over(self, old: AlertRuleSettings) -> AlertRuleSettings {
        AlertRuleSettings {
            name: self.name.unwrap_or(old.name),
            kind: old.kind,
            params: self.params.unwrap_or(old.params),
            severity: self.severity.unwrap_or(old.severity),
            for_secs: self.for_secs.unwrap_or(old.for_secs),
            repeat_secs: self.repeat_secs.unwrap_or(old.repeat_secs),
            channels: self.channels.unwrap_or(old.channels),
            enabled: self.enabled.unwrap_or(old.enabled),
        }
    }
}

fn target(rule: &AlertRule) -> (&'static str, String) {
    ("alert_rule", rule.id.to_string())
}

/// The kinds of rules with their parameters and defaults.
#[utoipa::path(get, path = "/api/v1/alerts/kinds",
    responses((status = 200, description = "`kind`, `title`, `description`, `limit` (`label`, \
            `min`, `max`, `default`, or null), `rate` (whether `by`, `provider`, `source` and \
            `min_messages` apply) and `days`"),
        (status = 403, description = "`alerts:read` is missing")))]
pub async fn kinds(u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsRead)?;
    let kinds: Vec<_> = AlertKind::ALL.iter().map(|k| k.info()).collect();
    Ok(Json(json!({ "data": kinds })))
}

/// All rules, and in `meta` the channels to choose from.
#[utoipa::path(get, path = "/api/v1/alerts/rules",
    responses((status = 200, description = "`meta.channels`: `id`, `name`, `enabled`; \
            `meta.notifications`: whether they are really sent"),
        (status = 403, description = "`alerts:read` is missing")))]
pub async fn list_rules(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsRead)?;
    let svc = s.services()?;
    let channels = svc.notifications.list().await?;
    let channels: Vec<_> = channels
        .iter()
        .map(|c| json!({ "id": c.id, "name": c.name, "enabled": c.enabled }))
        .collect();
    Ok(Json(json!({
        "data": svc.alerts.rules().await?,
        "meta": { "channels": channels, "notifications": integrations::notifications(svc).await? },
    })))
}

async fn check_channels(svc: &Services, wanted: Option<&Vec<Uuid>>) -> DomainResult<()> {
    let Some(wanted) = wanted.filter(|w| !w.is_empty()) else {
        return Ok(());
    };
    let known = svc.notifications.list().await?;
    if wanted.iter().all(|w| known.iter().any(|c| c.id == *w)) {
        Ok(())
    } else {
        Err(DomainError::validation(
            "a channel does not exist any more; load the page again",
        ))
    }
}

#[utoipa::path(post, path = "/api/v1/alerts/rules",
    request_body(content = Object, description = "`name` and `kind`; optional `params`, \
        `severity` (`warning`), `for_secs` (300), `repeat_secs`, `channels` and `enabled`"),
    responses((status = 201, description = "The rule"),
        (status = 400, description = "Settings that cannot work"),
        (status = 409, description = "The name is taken"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn create_rule(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<AlertRuleBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    let kind = b
        .kind
        .ok_or_else(|| DomainError::validation("choose what the rule watches"))?;
    check_channels(svc, b.channels.as_ref()).await?;
    let empty = AlertRuleSettings {
        name: String::new(),
        kind,
        params: Params::default(),
        severity: Severity::Warning,
        for_secs: 300,
        repeat_secs: None,
        channels: vec![],
        enabled: true,
    };
    let rule = svc.alerts.create_rule(&b.over(empty).checked()?).await?;
    let detail = json!(rule.settings);
    record_action(svc, &u, "alert_rule.create", target(&rule), true, detail).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": rule }))))
}

/// Turning a rule off ends its incidents.
#[utoipa::path(patch, path = "/api/v1/alerts/rules/{id}", params(("id" = String, Path)),
    request_body(content = Object, description = "As for creating; what is left out stays"),
    responses((status = 200, description = "The rule"),
        (status = 400, description = "Settings that cannot work"),
        (status = 404, description = "No such rule"),
        (status = 409, description = "The name is taken, or somebody has just changed it"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn update_rule(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<AlertRuleBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    let pid = id(&pid)?;
    let old = svc.alerts.rules().await?.into_iter().find(|r| r.id == pid);
    let old = old.ok_or_else(|| DomainError::not_found("no such alert rule"))?;
    if b.kind.is_some_and(|k| k != old.settings.kind) {
        return Err(DomainError::validation("the kind cannot be changed; add a new rule").into());
    }
    check_channels(svc, b.channels.as_ref()).await?;
    let new = b.over(old.settings.clone()).checked()?;
    let rule = svc.alerts.update_rule(pid, &old.settings, &new).await?;
    let detail = json!(rule.settings);
    record_action(svc, &u, "alert_rule.update", target(&rule), true, detail).await;
    Ok(Json(json!({ "data": rule })))
}

/// Its open incidents end.
#[utoipa::path(delete, path = "/api/v1/alerts/rules/{id}", params(("id" = String, Path)),
    responses((status = 204, description = "Deleted"),
        (status = 404, description = "No such rule"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn delete_rule(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    svc.alerts.delete_rule(id(&pid)?).await?;
    let target = ("alert_rule", pid);
    record_action(svc, &u, "alert_rule.delete", target, true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct IncidentsQuery {
    pub state: Option<IncidentState>,
    pub severity: Option<Severity>,
    pub page: Option<i64>,
}

/// Open ones first, then the latest.
#[utoipa::path(get, path = "/api/v1/alerts/incidents",
    params(("state" = Option<String>, Query, description = "`open`, `resolved` or `pending` \
            (not lasting long enough yet); without it all but the pending ones"),
        ("severity" = Option<String>, Query, description = "`info`, `warning` or `critical`"),
        ("page" = Option<i64>, Query)),
    responses((status = 200, description = "50 per page; `meta` has `total`, `page`, `limit`"),
        (status = 403, description = "`alerts:read` is missing")))]
pub async fn list_incidents(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<IncidentsQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsRead)?;
    let page = q.page.unwrap_or(1).clamp(1, MAX_PAGE);
    let filter = IncidentFilter {
        state: q.state,
        severity: q.severity,
        limit: PER_PAGE,
        offset: (page - 1) * PER_PAGE,
    };
    let (items, total) = s.services()?.alerts.incidents(&filter).await?;
    Ok(Json(json!({
        "data": items, "meta": { "total": total, "page": page, "limit": PER_PAGE },
    })))
}

/// One incident with everything that happened to it, and what was changed around it.
#[utoipa::path(get, path = "/api/v1/alerts/incidents/{id}", params(("id" = i64, Path)),
    responses((status = 200, description = "`events`: `at`, `kind`, `actor`, `text`; `context`: \
            `at`, `kind` (`config_version`, `deployment` or `maintenance`), `text`, `version`, \
            from 24 hours before the start to the end"),
        (status = 404, description = "No such incident"),
        (status = 403, description = "`alerts:read` is missing")))]
pub async fn get_incident(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsRead)?;
    let alerts = &s.services()?.alerts;
    let incident = alerts
        .incident(pid)
        .await?
        .ok_or_else(|| DomainError::not_found("no such incident"))?;
    let from = incident.started_at - Duration::hours(CONTEXT_HOURS);
    let to = incident.resolved_at.unwrap_or_else(Utc::now);
    let around = incident.started_at;
    let (events, context) = tokio::try_join!(alerts.events(pid), alerts.context(from, around, to))?;
    let mut data = json!(incident);
    data["events"] = json!(events);
    data["context"] = json!(context);
    Ok(Json(json!({ "data": data })))
}

/// Tell others that somebody takes care. Reminders stop.
#[utoipa::path(post, path = "/api/v1/alerts/incidents/{id}/acknowledge",
    params(("id" = i64, Path)),
    responses((status = 200, description = "The incident"),
        (status = 404, description = "No such incident"),
        (status = 409, description = "It is over, or already acknowledged"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn acknowledge(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    let incident = svc.alerts.acknowledge(pid, &u.0.email).await?;
    let detail = json!({ "rule": incident.rule, "subject": incident.subject });
    let target = ("incident", pid.to_string());
    record_action(svc, &u, "incident.acknowledge", target, true, detail).await;
    Ok(Json(json!({ "data": incident })))
}

#[derive(Debug, Deserialize)]
pub struct IncidentNoteBody {
    pub text: String,
}

#[utoipa::path(post, path = "/api/v1/alerts/incidents/{id}/notes", params(("id" = i64, Path)),
    request_body(content = Object, description = "`text`: at most 1,000 characters"),
    responses((status = 204, description = "Added"),
        (status = 400, description = "Empty or too long"),
        (status = 404, description = "No such incident"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn add_note(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<i64>,
    Json(b): Json<IncidentNoteBody>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    let text = checked_text(&b.text, "text", MAX_NOTE_CHARS)?;
    svc.alerts.note(pid, &u.0.email, &text).await?;
    let target = ("incident", pid.to_string());
    record_action(svc, &u, "incident.note", target, true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Silences that have not ended.
#[utoipa::path(get, path = "/api/v1/alerts/silences",
    responses((status = 200, description = "`rule_id`, `subject`, `until`, `reason`, \
            `created_by`, `created_at`"),
        (status = 403, description = "`alerts:read` is missing")))]
pub async fn list_silences(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsRead)?;
    Ok(Json(
        json!({ "data": s.services()?.alerts.silences().await? }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct SilenceBody {
    pub rule_id: Option<Uuid>,
    pub subject: Option<String>,
    pub until: DateTime<Utc>,
    pub reason: String,
}

/// Send nothing about a rule, a subject, or a subject of one rule until some time.
/// Incidents are still recorded.
#[utoipa::path(post, path = "/api/v1/alerts/silences",
    request_body(content = Object, description = "`rule_id`, `subject` or both; `until`, at most \
        30 days ahead; `reason`"),
    responses((status = 201, description = "The silence"),
        (status = 400, description = "Without a target, a reason or a usable end"),
        (status = 404, description = "No such rule"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn create_silence(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<SilenceBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    let new = NewSilence {
        rule_id: b.rule_id,
        subject: b.subject,
        until: b.until,
        reason: b.reason,
    }
    .checked(Utc::now())?;
    let silence = svc.alerts.silence(&new, &u.0.email).await?;
    let target = ("alert_silence", silence.id.to_string());
    let detail = json!(silence);
    record_action(svc, &u, "alert_silence.create", target, true, detail).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": silence }))))
}

/// End a silence now. If the problem continues, it is notified.
#[utoipa::path(delete, path = "/api/v1/alerts/silences/{id}", params(("id" = String, Path)),
    responses((status = 204, description = "Ended"),
        (status = 404, description = "No such silence, or it is over"),
        (status = 403, description = "`alerts:write` is missing")))]
pub async fn end_silence(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::AlertsWrite)?;
    let svc = s.services()?;
    svc.alerts.end_silence(id(&pid)?).await?;
    let target = ("alert_silence", pid);
    record_action(svc, &u, "alert_silence.end", target, true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

/// How many incidents are open.
#[utoipa::path(get, path = "/api/v1/alerts/summary",
    responses((status = 200, description = "`critical`, `warning`, `info`, `unacknowledged`"),
        (status = 403, description = "`alerts:read` is missing")))]
pub async fn summary(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::AlertsRead)?;
    Ok(Json(
        json!({ "data": s.services()?.alerts.summary().await? }),
    ))
}
