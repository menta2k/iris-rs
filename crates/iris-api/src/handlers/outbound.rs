//! Outbound config CRUD (US2): listeners, VMTAs, groups, routing rules, warmup,
//! blueprints, automation. Gated by `vmta:*` / `routing:*`; writes are audited.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::entity::{
    AutomationRule, DeliveryBlueprint, Listener, RoutingRule, Vmta, VmtaGroup, WarmupSchedule,
};
use iris_core::repo::{
    NewAutomationRule, NewBlueprint, NewListener, NewRoutingRule, NewVmta, NewVmtaGroup,
    NewWarmupSchedule,
};
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

/// Spec 008: a listener scope / VMTA owner must name a registered cluster node; a
/// typo would otherwise silently render on no node at all. Empty = unscoped.
async fn validate_node(
    svc: &crate::state::Services,
    field: &str,
    node: Option<&str>,
) -> Result<(), ApiError> {
    let Some(node) = node.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(());
    };
    let known = match &svc.node_registry {
        Some(registry) => registry.get(node).await?.is_some(),
        None => false,
    };
    if known {
        Ok(())
    } else {
        Err(DomainError::validation(format!(
            "{field}: '{node}' is not a registered cluster node"
        ))
        .into())
    }
}

// ---------- Listeners ----------
#[derive(Debug, Deserialize)]
pub struct ListenerBody {
    pub name: String,
    #[serde(default = "submission")]
    pub kind: String,
    #[serde(default = "bind_all")]
    pub bind: String,
    pub port: i32,
    /// EHLO/MX hostname the listener announces.
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub relay_allowlist: Vec<String>,
    #[serde(default)]
    pub tls_enabled: bool,
    #[serde(default)]
    pub tls_cert_path: String,
    #[serde(default)]
    pub tls_key_path: String,
    #[serde(default)]
    pub require_auth: bool,
    #[serde(default)]
    pub max_message_size: i64,
    /// Spec 007: authorized header `From:` domains for authenticated submissions.
    #[serde(default)]
    pub allowed_from_domains: Vec<String>,
    /// Spec 008: per-node scope. `None`/absent = all nodes; a node id = that node.
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn submission() -> String {
    "submission".into()
}
fn bind_all() -> String {
    "0.0.0.0".into()
}
fn opportunistic() -> String {
    "opportunistic".into()
}
fn yes() -> bool {
    true
}

/// Known listener kinds (purpose): inbound MX vs authorized submission.
const LISTENER_KINDS: [&str; 2] = ["inbound-mx", "submission"];

impl ListenerBody {
    /// Validate listener invariants (parity with the original iris listener
    /// model): a known kind, a sane port, a required EHLO hostname, TLS cert+key
    /// when TLS is on, a non-negative size cap, and an inbound-MX listener that
    /// relays for no one (its allowlist must be empty; loopback is always added
    /// at render time).
    fn validate(&self) -> Result<(), DomainError> {
        let name = self.name.trim();
        if name.is_empty() || name.len() > 64 {
            return Err(DomainError::validation(
                "listener name is required and must be at most 64 characters",
            ));
        }
        if !LISTENER_KINDS.contains(&self.kind.as_str()) {
            return Err(DomainError::validation(
                "kind must be 'inbound-mx' or 'submission'",
            ));
        }
        if self.bind.trim().is_empty() {
            return Err(DomainError::validation("bind address is required"));
        }
        if !(1..=65535).contains(&self.port) {
            return Err(DomainError::validation("port must be between 1 and 65535"));
        }
        let hostname = self.hostname.trim();
        if hostname.is_empty() || hostname.len() > 253 {
            return Err(DomainError::validation(
                "hostname (EHLO) is required and must be at most 253 characters",
            ));
        }
        if self.tls_enabled
            && (self.tls_cert_path.trim().is_empty() || self.tls_key_path.trim().is_empty())
        {
            return Err(DomainError::validation(
                "tls_cert_path and tls_key_path are required when TLS is enabled",
            ));
        }
        if self.max_message_size < 0 {
            return Err(DomainError::validation(
                "max_message_size must not be negative",
            ));
        }
        if self.kind == "inbound-mx" && self.relay_allowlist.iter().any(|h| !h.trim().is_empty()) {
            return Err(DomainError::validation(
                "an inbound-mx listener must not list relay hosts (it relays only for loopback)",
            ));
        }
        // Spec 007: allowed-From domains apply only to submission listeners, and
        // every entry must be a syntactically valid domain (stored lowercase).
        let has_allowed = self
            .allowed_from_domains
            .iter()
            .any(|d| !d.trim().is_empty());
        if self.kind != "submission" && has_allowed {
            return Err(DomainError::validation(
                "allowed_from_domains is only valid on a submission listener",
            ));
        }
        for d in &self.allowed_from_domains {
            if !is_valid_domain(d) {
                return Err(DomainError::validation(
                    "each allowed_from_domains entry must be a valid domain (no spaces, no '@', 1-253 chars)",
                ));
            }
        }
        Ok(())
    }

    fn into_new(self) -> NewListener {
        NewListener {
            name: self.name,
            kind: self.kind,
            bind: self.bind,
            port: self.port,
            hostname: self.hostname,
            relay_allowlist: self.relay_allowlist,
            tls_enabled: self.tls_enabled,
            tls_cert_path: self.tls_cert_path,
            tls_key_path: self.tls_key_path,
            require_auth: self.require_auth,
            max_message_size: self.max_message_size,
            // Normalize to lowercase on store; the snapshot further dedupes/sorts.
            allowed_from_domains: self
                .allowed_from_domains
                .into_iter()
                .map(|d| d.trim().to_ascii_lowercase())
                .filter(|d| !d.is_empty())
                .collect(),
            // Normalize an empty scope to "all nodes".
            node_id: self
                .node_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            enabled: self.enabled,
        }
    }
}

/// A syntactically valid DNS domain for an allowed-From entry: 1–253 chars, no
/// whitespace, no `@`, at least one dot-separated label, each label 1–63 chars of
/// `[A-Za-z0-9-]` not starting or ending with `-`. Comparison is case-insensitive.
pub(crate) fn is_valid_domain(d: &str) -> bool {
    let d = d.trim();
    if d.is_empty() || d.len() > 253 || d.contains('@') || d.contains(char::is_whitespace) {
        return false;
    }
    let labels: Vec<&str> = d.trim_end_matches('.').split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

fn listener_json(l: &Listener) -> Value {
    json!({
        "id": l.id, "name": l.name, "kind": l.kind, "bind": l.bind, "port": l.port,
        "hostname": l.hostname, "relay_allowlist": l.relay_allowlist,
        "tls_enabled": l.tls_enabled, "tls_cert_path": l.tls_cert_path, "tls_key_path": l.tls_key_path,
        "require_auth": l.require_auth, "max_message_size": l.max_message_size,
        "allowed_from_domains": l.allowed_from_domains, "node_id": l.node_id, "enabled": l.enabled,
    })
}

pub async fn list_listeners(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let items = s.services()?.outbound.list_listeners().await?;
    Ok(Json(
        json!({ "data": items.iter().map(listener_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_listener(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<ListenerBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    b.validate()?;
    let svc = s.services()?;
    validate_node(svc, "node_id", b.node_id.as_deref()).await?;
    let l = svc.outbound.create_listener(b.into_new()).await?;
    audit(svc, &u, "listener.create", &l.id.to_string()).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": listener_json(&l) })),
    ))
}
pub async fn update_listener(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<ListenerBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    b.validate()?;
    let svc = s.services()?;
    validate_node(svc, "node_id", b.node_id.as_deref()).await?;
    let l = svc
        .outbound
        .update_listener(id(&pid)?, b.into_new())
        .await?;
    audit(svc, &u, "listener.update", &pid).await;
    Ok(Json(json!({ "data": listener_json(&l) })))
}

// ---------- VMTAs ----------
#[derive(Debug, Deserialize)]
pub struct VmtaBody {
    pub name: String,
    pub ip_address: String,
    pub ehlo_domain: String,
    #[serde(default = "opportunistic")]
    pub tls_mode: String,
    #[serde(default)]
    pub egress_identity: Option<String>,
    #[serde(default)]
    pub proxy_server: Option<String>,
    /// Spec 008: the cluster node that owns/binds this egress IP (`None` = unmanaged).
    #[serde(default)]
    pub owner_node: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}
const TLS_MODES: [&str; 5] = [
    "opportunistic",
    "opportunistic_insecure",
    "required",
    "required_insecure",
    "disabled",
];

impl VmtaBody {
    fn validate(&self) -> Result<(), DomainError> {
        if !TLS_MODES.contains(&self.tls_mode.trim()) {
            return Err(DomainError::validation(format!(
                "tls_mode must be one of: {}",
                TLS_MODES.join(", ")
            )));
        }
        Ok(())
    }

    fn into_new(self) -> NewVmta {
        NewVmta {
            name: self.name,
            ip_address: self.ip_address,
            ehlo_domain: self.ehlo_domain,
            tls_mode: self.tls_mode,
            egress_identity: self.egress_identity,
            proxy_server: self.proxy_server,
            owner_node: self
                .owner_node
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            enabled: self.enabled,
        }
    }
}
fn vmta_json(v: &Vmta) -> Value {
    json!({ "id": v.id, "name": v.name, "ip_address": v.ip_address, "ehlo_domain": v.ehlo_domain, "tls_mode": v.tls_mode, "egress_identity": v.egress_identity, "proxy_server": v.proxy_server, "owner_node": v.owner_node, "enabled": v.enabled })
}
pub async fn list_vmtas(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let items = s.services()?.outbound.list_vmtas().await?;
    Ok(Json(
        json!({ "data": items.iter().map(vmta_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_vmta(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<VmtaBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    b.validate()?;
    let svc = s.services()?;
    validate_node(svc, "owner_node", b.owner_node.as_deref()).await?;
    let v = svc.outbound.create_vmta(b.into_new()).await?;
    audit(svc, &u, "vmta.create", &v.id.to_string()).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": vmta_json(&v) }))))
}
pub async fn update_vmta(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<VmtaBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    b.validate()?;
    let svc = s.services()?;
    validate_node(svc, "owner_node", b.owner_node.as_deref()).await?;
    let v = svc.outbound.update_vmta(id(&pid)?, b.into_new()).await?;
    audit(svc, &u, "vmta.update", &pid).await;
    Ok(Json(json!({ "data": vmta_json(&v) })))
}

// ---------- VMTA groups ----------
#[derive(Debug, Deserialize)]
pub struct GroupMemberBody {
    pub vmta_id: String,
    #[serde(default = "one")]
    pub weight: i32,
}
fn one() -> i32 {
    1
}
#[derive(Debug, Deserialize)]
pub struct GroupBody {
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub members: Vec<GroupMemberBody>,
}
impl GroupBody {
    fn into_new(self) -> Result<NewVmtaGroup, DomainError> {
        let mut members = Vec::with_capacity(self.members.len());
        for m in self.members {
            members.push((id(&m.vmta_id)?, m.weight));
        }
        Ok(NewVmtaGroup {
            name: self.name,
            enabled: self.enabled,
            members,
        })
    }
}
fn group_json(g: &VmtaGroup) -> Value {
    json!({ "id": g.id, "name": g.name, "enabled": g.enabled,
        "members": g.members.iter().map(|m| json!({ "vmta_id": m.vmta_id, "vmta_name": m.vmta_name, "weight": m.weight })).collect::<Vec<_>>() })
}
pub async fn list_groups(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let items = s.services()?.outbound.list_vmta_groups().await?;
    Ok(Json(
        json!({ "data": items.iter().map(group_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_group(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<GroupBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let g = svc.outbound.create_vmta_group(b.into_new()?).await?;
    audit(svc, &u, "vmta_group.create", &g.id.to_string()).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": group_json(&g) }))))
}
pub async fn update_group(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<GroupBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let g = svc
        .outbound
        .update_vmta_group(id(&pid)?, b.into_new()?)
        .await?;
    audit(svc, &u, "vmta_group.update", &pid).await;
    Ok(Json(json!({ "data": group_json(&g) })))
}

// ---------- Routing rules ----------
#[derive(Debug, Deserialize)]
pub struct RoutingBody {
    #[serde(default = "hundred")]
    pub priority: i32,
    /// `recipient_domain` | `recipient_email` | `sender_ip` | `mailclass`.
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
        NewRoutingRule {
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
            mailclass: self.mailclass,
            egress_pool: self.egress_pool,
            enabled: self.enabled,
        }
    }
}
fn routing_json(r: &RoutingRule) -> Value {
    json!({ "id": r.id, "priority": r.priority, "match_type": r.match_type, "match_header": r.match_header, "match_conditions": r.match_conditions,
        "match_recipient": r.match_recipient, "match_sender_ip": r.match_sender_ip, "mailclass": r.mailclass, "egress_pool": r.egress_pool, "enabled": r.enabled })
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
    Json(b): Json<RoutingBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::RoutingWrite)?;
    b.validate()?;
    let svc = s.services()?;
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
    Json(b): Json<RoutingBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    b.validate()?;
    let svc = s.services()?;
    let r = svc
        .outbound
        .update_routing_rule(id(&pid)?, b.into_new())
        .await?;
    audit(svc, &u, "routing_rule.update", &pid).await;
    Ok(Json(json!({ "data": routing_json(&r) })))
}

// ---------- Warmup ----------
#[derive(Debug, Deserialize)]
pub struct WarmupBody {
    #[serde(default)]
    pub vmta_id: Option<String>,
    #[serde(default)]
    pub ip: Option<String>,
    #[serde(default)]
    pub curve: Value,
    #[serde(default = "active")]
    pub status: String,
    #[serde(default)]
    pub stage: i32,
}
fn active() -> String {
    "active".into()
}
impl WarmupBody {
    fn into_new(self) -> Result<NewWarmupSchedule, DomainError> {
        let vmta_id = match self.vmta_id {
            Some(v) => Some(id(&v)?),
            None => None,
        };
        Ok(NewWarmupSchedule {
            vmta_id,
            ip: self.ip,
            curve: if self.curve.is_null() {
                json!({})
            } else {
                self.curve
            },
            status: self.status,
            stage: self.stage,
        })
    }
}
fn warmup_json(w: &WarmupSchedule) -> Value {
    json!({ "id": w.id, "vmta_id": w.vmta_id, "ip": w.ip, "curve": w.curve, "status": w.status, "stage": w.stage })
}
pub async fn list_warmup(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let items = s.services()?.outbound.list_warmup().await?;
    Ok(Json(
        json!({ "data": items.iter().map(warmup_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_warmup(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<WarmupBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let w = svc.outbound.create_warmup(b.into_new()?).await?;
    audit(svc, &u, "warmup.create", &w.id.to_string()).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": warmup_json(&w) })),
    ))
}
pub async fn update_warmup(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<WarmupBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let w = svc.outbound.update_warmup(id(&pid)?, b.into_new()?).await?;
    audit(svc, &u, "warmup.update", &pid).await;
    Ok(Json(json!({ "data": warmup_json(&w) })))
}
pub async fn pause_warmup(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let w = svc.outbound.set_warmup_status(id(&pid)?, "paused").await?;
    audit(svc, &u, "warmup.pause", &pid).await;
    Ok(Json(json!({ "data": warmup_json(&w) })))
}
pub async fn resume_warmup(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let w = svc.outbound.set_warmup_status(id(&pid)?, "active").await?;
    audit(svc, &u, "warmup.resume", &pid).await;
    Ok(Json(json!({ "data": warmup_json(&w) })))
}
pub async fn warmup_stats(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    // Stats are derived from mail_records (US3); until then, per-schedule stage.
    let items = s.services()?.outbound.list_warmup().await?;
    let stats: Vec<Value> = items
        .iter()
        .map(|w| json!({ "id": w.id, "stage": w.stage, "status": w.status }))
        .collect();
    Ok(Json(json!({ "data": stats })))
}

// ---------- Blueprints ----------
#[derive(Debug, Deserialize)]
pub struct BlueprintBody {
    pub name: String,
    #[serde(default)]
    pub content: Value,
    #[serde(default = "draft")]
    pub status: String,
}
fn draft() -> String {
    "draft".into()
}
impl BlueprintBody {
    fn into_new(self) -> NewBlueprint {
        NewBlueprint {
            name: self.name,
            content: if self.content.is_null() {
                json!({})
            } else {
                self.content
            },
            status: self.status,
        }
    }
}
fn blueprint_json(b: &DeliveryBlueprint) -> Value {
    json!({ "id": b.id, "name": b.name, "content": b.content, "status": b.status })
}
pub async fn list_blueprints(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let items = s.services()?.outbound.list_blueprints().await?;
    Ok(Json(
        json!({ "data": items.iter().map(blueprint_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_blueprint(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<BlueprintBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let bp = svc.outbound.create_blueprint(b.into_new()).await?;
    audit(svc, &u, "blueprint.create", &bp.id.to_string()).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": blueprint_json(&bp) })),
    ))
}
pub async fn update_blueprint(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<BlueprintBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let bp = svc
        .outbound
        .update_blueprint(id(&pid)?, b.into_new())
        .await?;
    audit(svc, &u, "blueprint.update", &pid).await;
    Ok(Json(json!({ "data": blueprint_json(&bp) })))
}
pub async fn seed_blueprints(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    // Idempotent built-in seeds (names unique → conflicts skipped).
    let builtins = [
        ("standard", json!({ "throttle": "default" })),
        ("aggressive", json!({ "throttle": "high" })),
    ];
    let mut created = 0;
    for (name, content) in builtins {
        match svc
            .outbound
            .create_blueprint(NewBlueprint {
                name: name.into(),
                content,
                status: "active".into(),
            })
            .await
        {
            Ok(_) => created += 1,
            Err(e) if e.kind() == iris_core::ErrorKind::Conflict => {}
            Err(e) => return Err(e.into()),
        }
    }
    audit(svc, &u, "blueprint.seed", "builtins").await;
    Ok(Json(json!({ "data": { "created": created } })))
}

// ---------- Automation ----------
#[derive(Debug, Deserialize)]
pub struct AutomationBody {
    pub name: String,
    #[serde(default)]
    pub rule: Value,
    #[serde(default = "active")]
    pub status: String,
}
impl AutomationBody {
    fn into_new(self) -> NewAutomationRule {
        NewAutomationRule {
            name: self.name,
            rule: if self.rule.is_null() {
                json!({})
            } else {
                self.rule
            },
            status: self.status,
        }
    }
}
fn automation_json(a: &AutomationRule) -> Value {
    json!({ "id": a.id, "name": a.name, "rule": a.rule, "status": a.status })
}
pub async fn list_automation(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let items = s.services()?.outbound.list_automation().await?;
    Ok(Json(
        json!({ "data": items.iter().map(automation_json).collect::<Vec<_>>() }),
    ))
}
pub async fn create_automation(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<AutomationBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let a = svc.outbound.create_automation(b.into_new()).await?;
    audit(svc, &u, "automation.create", &a.id.to_string()).await;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "data": automation_json(&a) })),
    ))
}
pub async fn update_automation(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<AutomationBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    let a = svc
        .outbound
        .update_automation(id(&pid)?, b.into_new())
        .await?;
    audit(svc, &u, "automation.update", &pid).await;
    Ok(Json(json!({ "data": automation_json(&a) })))
}

async fn audit(svc: &crate::state::Services, actor: &AuthUser, action: &str, target_id: &str) {
    let actor_id = Uuid::parse_str(&actor.0.sub).ok();
    crate::audit::record(
        svc.audit.as_ref(),
        iris_core::repo::NewAuditEntry {
            actor_user_id: actor_id,
            actor_email: Some(actor.0.email.clone()),
            action: action.to_string(),
            target_type: Some("outbound".into()),
            target_id: Some(target_id.to_string()),
            success: true,
            detail: json!({}),
            request_id: None,
        },
    )
    .await;
}

#[cfg(test)]
mod allowed_from_tests {
    use super::is_valid_domain;

    #[test]
    fn accepts_valid_domains() {
        for d in [
            "example.com",
            "example.net",
            "mail.example.com",
            "a.b.c.example.com",
            "x-y.example.org",
        ] {
            assert!(is_valid_domain(d), "{d} should be valid");
        }
    }

    #[test]
    fn rejects_invalid_domains() {
        for d in [
            "",               // empty
            "cars",           // single label
            "cars .bg",       // space
            "no@example.com", // '@'
            "-example.com",   // leading hyphen label
            "cars-.bg",       // trailing hyphen label
            "cars..bg",       // empty label
            "ca_rs.bg",       // underscore not allowed
        ] {
            assert!(!is_valid_domain(d), "{d:?} should be invalid");
        }
    }

    #[test]
    fn rejects_overlong_domain() {
        let long = format!("{}.com", "a".repeat(260));
        assert!(!is_valid_domain(&long));
    }
}
