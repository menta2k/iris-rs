//! The operator's own rules for failed messages (spec 018 US3).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::bounce_rule::{decide, BounceRuleSettings, RuleAction, Verdict, MAX_BOUNCE_RULES};
use iris_core::cause::Cause;
use iris_core::cause_policy::{judge, Failed};
use iris_core::{BounceRule, DomainError, Permission};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use uuid::Uuid;

use super::deliverability::id;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

const MAX_RESPONSE_BYTES: usize = 10_000;

/// Creating: `pattern` and `action` are needed. Changing: what is left out stays.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BounceRuleBody {
    pub pattern: Option<String>,
    pub note: Option<String>,
    pub action: Option<RuleAction>,
    pub min_attempts: Option<u32>,
    /// `null`: as in Global settings.
    #[serde(default, deserialize_with = "given")]
    pub suppress_ttl: Option<Option<u32>>,
    pub enabled: Option<bool>,
    /// For the action `assign`: the cause the rule gives (spec 037).
    #[serde(default, deserialize_with = "given")]
    pub cause: Option<Option<Cause>>,
}

/// Tells `null` from a value that was left out.
pub(super) fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(d).map(Some)
}

impl BounceRuleBody {
    fn over(self, old: BounceRuleSettings) -> BounceRuleSettings {
        let action = self.action.unwrap_or(old.action);
        // A rule that no longer gives a cause loses it without being told.
        let kept = old.cause.filter(|_| action == RuleAction::Assign);
        BounceRuleSettings {
            pattern: self.pattern.unwrap_or(old.pattern),
            note: self.note.unwrap_or(old.note),
            action,
            min_attempts: self.min_attempts.unwrap_or(old.min_attempts),
            suppress_ttl: self.suppress_ttl.unwrap_or(old.suppress_ttl),
            enabled: self.enabled.unwrap_or(old.enabled),
            cause: self.cause.unwrap_or(kept),
        }
    }
}

fn target(rule: &BounceRule) -> (&'static str, String) {
    ("bounce_rule", rule.id.to_string())
}

/// The rules in the order in which they decide.
#[utoipa::path(get, path = "/api/v1/bounce-rules",
    responses((status = 200, description = "`position`, `pattern`, `note`, `action` \
            (`suppress`, `soft`, `ignore`, or `assign` with a `cause`), `min_attempts`, \
            `suppress_ttl`, `enabled`"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    Ok(Json(json!({ "data": s.services()?.bounces.list().await? })))
}

/// Add a rule after the others. It takes effect within seconds.
#[utoipa::path(post, path = "/api/v1/bounce-rules",
    request_body(content = Object, description = "`pattern` (`5.2.2`, `5.7.*`, `550` or a part \
        of the answer) and `action`; optional `note`, `min_attempts`, `suppress_ttl` in seconds \
        and `enabled`"),
    responses((status = 201, description = "The rule"),
        (status = 400, description = "Unusable, or there are 200 already"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn create(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<BounceRuleBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    let action = b
        .action
        .ok_or_else(|| DomainError::validation("choose what the rule does"))?;
    let empty = BounceRuleSettings {
        pattern: String::new(),
        note: String::new(),
        action,
        min_attempts: 1,
        suppress_ttl: None,
        enabled: true,
        cause: None,
    };
    let rule = svc.bounces.create(b.over(empty).checked()?).await?;
    let detail = json!(rule.settings);
    record_action(svc, &u, "bounce_rule.create", target(&rule), true, detail).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": rule }))))
}

#[utoipa::path(patch, path = "/api/v1/bounce-rules/{id}",
    params(("id" = String, Path)),
    request_body(content = Object, description = "As for creating; what is left out stays"),
    responses((status = 200, description = "The rule"),
        (status = 404, description = "No such rule"),
        (status = 409, description = "Somebody has changed it at this moment"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn update(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<BounceRuleBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    let pid = id(&pid)?;
    let old = svc.bounces.list().await?.into_iter().find(|r| r.id == pid);
    let old = old.ok_or_else(|| DomainError::not_found("bounce rule not found"))?;
    let new = b.over(old.settings.clone()).checked()?;
    let rule = svc.bounces.update(pid, &old.settings, new).await?;
    let detail = json!(rule.settings);
    record_action(svc, &u, "bounce_rule.update", target(&rule), true, detail).await;
    Ok(Json(json!({ "data": rule })))
}

#[utoipa::path(delete, path = "/api/v1/bounce-rules/{id}",
    params(("id" = String, Path)),
    responses((status = 204, description = "Deleted; suppressions it made stay"),
        (status = 404, description = "No such rule"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    svc.bounces.delete(id(&pid)?).await?;
    let target = ("bounce_rule", pid);
    record_action(svc, &u, "bounce_rule.delete", target, true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct RuleOrderBody {
    pub ids: Vec<Uuid>,
}

/// Decide the order. The first rule that matches counts.
#[utoipa::path(put, path = "/api/v1/bounce-rules/order",
    request_body(content = Object, description = "`ids` of all rules, the first one first"),
    responses((status = 200, description = "The rules in their new order"),
        (status = 409, description = "These are not all rules; load them again"),
        (status = 403, description = "`suppression:write` is missing")))]
pub async fn reorder(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RuleOrderBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    let svc = s.services()?;
    svc.bounces.reorder(&b.ids).await?;
    let target = ("bounce_rule", "order".to_string());
    let detail = json!({ "ids": b.ids });
    record_action(svc, &u, "bounce_rule.reorder", target, true, detail).await;
    Ok(Json(json!({ "data": svc.bounces.list().await? })))
}

#[derive(Debug, Deserialize)]
pub struct RuleTestBody {
    pub response: String,
}

/// What would happen after such an answer. Changes nothing.
#[utoipa::path(post, path = "/api/v1/bounce-rules/test",
    request_body(content = Object, description = "`response`: what the server answered"),
    responses((status = 200, description = "`cause` of the failure, `assigned_by` (the rule that \
            gave it, or null: Iris recognised it), `outcome` (`policy`, `watch` or `as_before`) \
            and `summary`; and as before the policies of causes: `rule` that decides (or null: \
            Iris itself), `action` (`suppress`, `count` or `none`) and `explanation`"),
        (status = 403, description = "`suppression:read` is missing")))]
pub async fn test(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RuleTestBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionRead)?;
    if b.response.trim().is_empty() || b.response.len() > MAX_RESPONSE_BYTES {
        return Err(DomainError::validation("enter the answer of the server").into());
    }
    let svc = s.services()?;
    let (rules, settings) = (svc.bounces.list().await?, svc.global_settings.get().await?);
    let policies = svc.causes.list().await?;
    let failed = Failed::Finally { expired: false };
    let judgement = judge(&rules, &policies, &settings, &b.response, failed);
    let decision = decide(&rules, &settings, &b.response, false);
    let action = match decision.verdict {
        Verdict::Suppress { .. } => "suppress",
        Verdict::SuppressAfter { .. } | Verdict::Count { .. } => "count",
        Verdict::Nothing => "none",
    };
    Ok(Json(json!({ "data": {
        "rule": decision.rule, "action": action, "explanation": decision.explanation(),
        "cause": judgement.cause, "cause_label": judgement.cause.label(),
        "assigned_by": judgement.assigned_by, "outcome": judgement.outcome(),
        "summary": judgement.summary(),
        "effective": effective(&judgement),

    } })))
}

fn effective(judgement: &iris_core::cause_policy::Judgement<'_>) -> Value {
    let (action, threshold, ttl_secs) = match judgement.legacy.as_ref().map(|d| d.verdict) {
        Some(Verdict::Suppress { ttl_secs }) => ("suppress", Some(1), ttl_secs),
        Some(
            Verdict::SuppressAfter { failures, ttl_secs } | Verdict::Count { failures, ttl_secs },
        ) => ("count", Some(failures), ttl_secs),
        Some(Verdict::Nothing) => ("none", None, None),
        None if judgement.policy.is_some() => ("policy", None, None),
        None => ("none", None, None),
    };
    json!({
        "action": action, "threshold": threshold, "ttl_secs": ttl_secs,
        "policy": judgement.policy.map(|p| json!({
            "threshold": p.threshold, "period_secs": p.period_secs, "durations": p.durations,
        })),
        "legacy_reason": judgement.legacy.as_ref().map(|d| d.explanation()),
    })
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewBody {
    days: u32,
    id: Option<Uuid>,
    rule: BounceRuleBody,
}

/// Compare a draft with the saved rules without changing either mail or configuration.
#[utoipa::path(post, path = "/api/v1/bounce-rules/preview",
    request_body(content = Object, description = "days (1–30), optional existing rule id, and rule draft"),
    responses(
        (status = 200, description = "Sample denominator and aggregate changes"),
        (status = 400, description = "Invalid interval or rule draft"),
        (status = 403, description = "Both suppression:write and mail:read are required"),
        (status = 404, description = "The rule being edited no longer exists"),
    ))]
pub async fn preview(
    State(s): State<AppState>,
    u: AuthUser,
    Json(body): Json<PreviewBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SuppressionWrite)?;
    u.require(Permission::MailRead)?;
    if !(1..=30).contains(&body.days) {
        return Err(DomainError::validation("choose a range of 1 to 30 days").into());
    }
    let svc = s.services()?;
    let rules = svc.bounces.list().await?;
    let draft = apply_draft(&rules, body.id, body.rule)?;
    let since = chrono::Utc::now() - chrono::Duration::days(i64::from(body.days));
    let (settings, policies, replies) = tokio::try_join!(
        svc.global_settings.get(),
        svc.causes.list(),
        svc.mail.bounce_sample(since),
    )?;
    let mut classified = 0;
    let mut policy_changed = 0;
    let mut changed = 0;
    for reply in &replies {
        let failed = Failed::Finally { expired: false };
        let before = judge(&rules, &policies, &settings, reply, failed);
        let after = judge(&draft, &policies, &settings, reply, failed);
        let cause = before.cause != after.cause;
        let action = before.outcome() != after.outcome()
            || before.policy != after.policy
            || before.legacy.as_ref().map(|d| d.verdict)
                != after.legacy.as_ref().map(|d| d.verdict);
        classified += usize::from(cause);
        policy_changed += usize::from(action);
        changed += usize::from(cause || action);
    }
    Ok(Json(json!({"data": {
        "sampled": replies.len(), "changed": changed, "unchanged": replies.len() - changed,
        "cause_changed": classified, "action_changed": policy_changed,
    }})))
}

fn apply_draft(
    rules: &[BounceRule],
    id: Option<Uuid>,
    draft: BounceRuleBody,
) -> Result<Vec<BounceRule>, DomainError> {
    let mut changed = rules.to_vec();
    if let Some(id) = id {
        let rule = changed
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| DomainError::not_found("bounce rule not found"))?;
        rule.settings = draft.over(rule.settings.clone()).checked()?;
    } else {
        if changed.len() >= MAX_BOUNCE_RULES {
            return Err(DomainError::validation("there are already 200 rules"));
        }
        let action = draft
            .action
            .ok_or_else(|| DomainError::validation("choose what the rule does"))?;
        let seed = BounceRuleSettings {
            pattern: String::new(),
            note: String::new(),
            action,
            min_attempts: 1,
            suppress_ttl: None,
            enabled: true,
            cause: None,
        };
        changed.push(BounceRule {
            id: Uuid::nil(),
            position: changed.len() as i32 + 1,
            settings: draft.over(seed).checked()?,
        });
    }
    Ok(changed)
}
