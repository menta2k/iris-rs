//! Routing rules: which mail goes through which VMTA or group.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::entity::{RoutingRule, MAX_RULE_NAME};
use iris_core::repo::NewRoutingRule;
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::outbound::{audit, id, yes};
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct RoutingBody {
    /// Left as it is when omitted.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "hundred")]
    pub priority: i32,
    /// `recipient_domain` | `recipient_email` | `sender_ip` | `mailclass` | `sender_domain`.
    /// Empty is inferred from whichever match field is populated.
    #[serde(default)]
    pub match_type: String,
    #[serde(default)]
    pub match_header: Option<String>,
    #[serde(default)]
    pub match_conditions: Value,
    #[serde(default)]
    pub match_recipient: Option<String>,
    #[serde(default)]
    pub match_sender_ip: Option<String>,
    /// The domain of the From address, for `sender_domain`.
    #[serde(default)]
    pub match_sender_domain: Option<String>,
    #[serde(default = "default_class")]
    pub mailclass: String,
    #[serde(default)]
    pub egress_pool: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn hundred() -> i32 {
    100
}
fn default_class() -> String {
    "default".into()
}
fn non_empty(o: &Option<String>) -> bool {
    o.as_deref().map(str::trim).is_some_and(|s| !s.is_empty())
}

impl RoutingBody {
    /// Resolve the match type: explicit when given, otherwise inferred from the
    /// populated legacy field (sender IP → `sender_ip`, header → `mailclass`,
    /// else recipient → `recipient_domain`).
    fn resolved_match_type(&self) -> String {
        if !self.match_type.trim().is_empty() {
            return self.match_type.trim().to_string();
        }
        if non_empty(&self.match_sender_ip) {
            "sender_ip".into()
        } else if non_empty(&self.match_header) {
            "mailclass".into()
        } else {
            "recipient_domain".into()
        }
    }

    /// Validate that the field the chosen match type needs is present.
    fn validate(&self) -> Result<(), DomainError> {
        if !(1..=100_000).contains(&self.priority) {
            return Err(DomainError::validation(
                "priority must be between 1 and 100000",
            ));
        }
        if let Some(name) = self.name.as_deref().map(str::trim) {
            let unusable = name.is_empty() || name.chars().any(char::is_control);
            if unusable || name.chars().count() > MAX_RULE_NAME {
                return Err(DomainError::validation(
                    "name must have 1 to 100 characters, all in one line",
                ));
            }
        }
        match self.resolved_match_type().as_str() {
            "recipient_domain" | "recipient_email" => {
                if !non_empty(&self.match_recipient) {
                    return Err(DomainError::validation(
                        "match_recipient is required for a recipient match",
                    ));
                }
            }
            "sender_ip" => {
                if !non_empty(&self.match_sender_ip) {
                    return Err(DomainError::validation(
                        "match_sender_ip is required for a sender-IP match",
                    ));
                }
            }
            "sender_domain" => {
                let domain = self
                    .match_sender_domain
                    .as_deref()
                    .unwrap_or_default()
                    .trim();
                if !iris_core::is_valid_domain(domain) {
                    return Err(DomainError::validation(
                        "match_sender_domain must be a domain name for a From-domain match",
                    ));
                }
            }
            "mailclass" => {
                // A mailclass rule matches on either a single header (legacy:
                // match_header + match_conditions.equals) or an OR-list of
                // {header, value} pairs under match_conditions.any — matching
                // when ANY condition matches. At least one must be present.
                let has_single = non_empty(&self.match_header);
                let has_any = self
                    .match_conditions
                    .get("any")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter().any(|c| {
                            let h = c.get("header").and_then(Value::as_str).unwrap_or("").trim();
                            let v = c.get("value").and_then(Value::as_str).unwrap_or("").trim();
                            !h.is_empty() && !v.is_empty()
                        })
                    });
                if !has_single && !has_any {
                    return Err(DomainError::validation(
                        "a mailclass match needs a header name or at least one header/value condition",
                    ));
                }
            }
            other => {
                return Err(DomainError::validation(format!(
                    "unknown match_type '{other}'"
                )));
            }
        }
        if self.egress_pool.trim().is_empty() {
            return Err(DomainError::validation("egress_pool is required"));
        }
        Ok(())
    }

    fn into_new(self) -> NewRoutingRule {
        let match_type = self.resolved_match_type();
        let from_domain = match_type == "sender_domain";
        NewRoutingRule {
            name: self.name.map(|n| n.trim().to_string()),
            priority: self.priority,
            match_type,
            match_header: self.match_header,
            match_conditions: if self.match_conditions.is_null() {
                json!({})
            } else {
                self.match_conditions
            },
            match_recipient: self.match_recipient,
            match_sender_ip: self.match_sender_ip,
            match_sender_domain: self
                .match_sender_domain
                .filter(|_| from_domain)
                .map(|d| d.trim().trim_end_matches('.').to_ascii_lowercase()),
            mailclass: self.mailclass,
            egress_pool: self.egress_pool.trim().into(),
            enabled: self.enabled,
        }
    }
}
/// The name to save. Records only have the name, so two rules must not share one.
async fn check_rule_name(
    svc: &crate::state::Services,
    name: Option<&str>,
    own: Option<Uuid>,
) -> Result<Option<String>, ApiError> {
    let Some(given) = name.map(str::trim) else {
        return Ok(None);
    };
    let name = given.to_lowercase();
    let rules = svc.outbound.list_routing_rules().await?;
    // The generated name, sent back by the form: it keeps following what the rule matches.
    let generated = |r: &RoutingRule| Some(r.id) == own && r.name.is_empty() && r.label() == given;
    if rules.iter().any(generated) {
        return Ok(None);
    }
    let taken = |r: &RoutingRule| Some(r.id) != own && r.label().to_lowercase() == name;
    if rules.iter().any(taken) {
        return Err(DomainError::conflict("another routing rule has this name").into());
    }
    Ok(Some(given.to_string()))
}
fn routing_json(r: &RoutingRule) -> Value {
    json!({ "id": r.id, "name": r.label(), "priority": r.priority, "match_type": r.match_type, "match_header": r.match_header, "match_conditions": r.match_conditions,
        "match_recipient": r.match_recipient, "match_sender_ip": r.match_sender_ip, "match_sender_domain": r.match_sender_domain, "mailclass": r.mailclass, "egress_pool": r.egress_pool, "enabled": r.enabled })
}
pub async fn list_routing(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingRead)?;
    let items = s.services()?.outbound.list_routing_rules().await?;
    Ok(Json(
        json!({ "data": items.iter().map(routing_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_routing(
    State(s): State<AppState>,
    u: AuthUser,
    Json(mut b): Json<RoutingBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::RoutingWrite)?;
    b.validate()?;
    let svc = s.services()?;
    super::routing_target::check(svc, b.enabled, &b.egress_pool).await?;
    b.name = check_rule_name(svc, b.name.as_deref(), None).await?;
    let r = svc.outbound.create_routing_rule(b.into_new()).await?;
    audit(svc, &u, "routing_rule.create", &r.id.to_string()).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": routing_json(&r) })),
    ))
}
pub async fn update_routing(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(mut b): Json<RoutingBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    b.validate()?;
    let svc = s.services()?;
    super::routing_target::check(svc, b.enabled, &b.egress_pool).await?;
    b.name = check_rule_name(svc, b.name.as_deref(), Some(id(&pid)?)).await?;
    let r = svc
        .outbound
        .update_routing_rule(id(&pid)?, b.into_new())
        .await?;
    audit(svc, &u, "routing_rule.update", &pid).await;
    Ok(Json(json!({ "data": routing_json(&r) })))
}
