//! Cluster-health endpoints (spec 002-cluster-ha US6): read-only views of
//! leadership/quorum (`/cluster/status`) and the event-sync backlog
//! (`/cluster/buffer`), gated by `cluster:read`. See contracts/cluster-api.yaml.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_cluster::{ClusterOverview, RegisterOutcome, Role};
use iris_core::entity::{Listener, NodeRegistration};
use iris_core::Permission;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

/// Pure mapping of a cluster overview to the `ClusterStatus` response body, so
/// it is unit-testable without an HTTP stack or a running cluster. The `nodes`
/// array reflects the real membership from the local node's Raft metrics (on a
/// follower, peers it cannot directly observe are reported with `healthy:true`,
/// since only an explicit replication failure proves a member unhealthy).
fn status_json(enabled: bool, ov: &ClusterOverview) -> Value {
    let nodes: Vec<Value> = ov
        .members
        .iter()
        .map(|m| {
            let role = if m.is_leader {
                "leader"
            } else if m.is_voter {
                "follower"
            } else {
                "learner"
            };
            json!({
                "node_id": m.node_id.as_str(),
                "role": role,
                "membership_status": if m.is_voter { "voting" } else { "learner" },
                "healthy": m.reachable != Some(false),
            })
        })
        .collect();
    json!({
        "data": {
            "enabled": enabled,
            "leader_id": ov.leader_id.as_ref().map(|n| n.as_str().to_string()),
            "term": ov.term.get(),
            "has_quorum": ov.has_quorum,
            "nodes": nodes,
        }
    })
}

/// Node-identity registration request (003 US2, contracts/node-registration.md).
/// Facts only — operator intent (pool/routing) is deliberately absent from the
/// schema, so a re-registration can never rewrite it (FR-016); any such extra
/// field in the JSON is ignored.
#[derive(Debug, Deserialize)]
pub struct RegisterNodeRequest {
    pub node_id: String,
    #[serde(default)]
    pub listeners: Vec<ListenerSpec>,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub spool_paths: SpoolPaths,
    #[serde(default)]
    pub owned_egress_ips: Vec<String>,
    #[serde(default)]
    pub proxy_endpoint: Option<String>,
    #[serde(default = "default_policy_format")]
    pub policy_format_supported: i32,
}

fn default_policy_format() -> i32 {
    1
}

#[derive(Debug, Default, Deserialize)]
pub struct SpoolPaths {
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub meta: String,
}

#[derive(Debug, Deserialize)]
pub struct ListenerSpec {
    pub bind: String,
    pub port: i32,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_listener_kind")]
    pub kind: String,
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
    #[serde(default)]
    pub relay_allowlist: Vec<String>,
    #[serde(default)]
    pub allowed_from_domains: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_listener_kind() -> String {
    "inbound-mx".into()
}
fn default_true() -> bool {
    true
}

impl ListenerSpec {
    fn into_listener(self) -> Listener {
        Listener {
            id: Uuid::new_v4(),
            name: if self.name.is_empty() {
                format!("{}:{}", self.bind, self.port)
            } else {
                self.name
            },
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
            allowed_from_domains: self.allowed_from_domains,
            enabled: self.enabled,
        }
    }
}

// ===========================================================================
// Spec 008: operator-managed per-node cluster identity (listeners + egress).
// The `cluster_nodes` registry is authoritative; config seeds it once. These
// endpoints let an operator view/edit a node's listeners + egress identity, and
// the target node re-renders on its next reconcile (no restart). Writes are
// leader-only (parity with config apply / register_node) and audited.
// ===========================================================================

/// Shared `cluster:read` JSON view of a node's identity (no secret material —
/// `tls_key_path` is a path only). `Listener` is `Serialize`, so the listener
/// array is emitted by serde directly.
fn node_identity_json(n: &iris_core::entity::ClusterNode) -> Value {
    json!({
        "node_id": n.node_id,
        "status": n.status,
        "hostname": n.hostname,
        "listeners": n.listeners,
        "owned_egress_ips": n.owned_egress_ips,
        "proxy_endpoint": n.proxy_endpoint,
    })
}

/// Leader-only guard for identity writes: on a follower, 409 with a leader hint
/// (parity with `register_node` and config apply, FR-010).
fn require_leader(svc: &crate::state::Services) -> Result<(), ApiError> {
    let st = svc.leadership.state();
    if st.role != Role::Leader {
        let hint = st
            .leader_id
            .as_ref()
            .map(|n| format!(" (current leader: {})", n.as_str()))
            .unwrap_or_default();
        return Err(iris_core::DomainError::conflict(format!(
            "this node is not the cluster leader; make cluster-identity changes on the leader node{hint}"
        ))
        .into());
    }
    Ok(())
}

/// Validate an operator-supplied listener set for one node (spec 008, boundary
/// validation FR-008): known kind, bindable IP, port in range, required EHLO
/// hostname, TLS cert+key when TLS is on, no relay hosts on inbound-mx,
/// submission-only allowed-From domains, and unique `bind:port` within the node.
pub(crate) fn validate_node_listeners(
    listeners: &[Listener],
) -> Result<(), iris_core::DomainError> {
    use iris_core::DomainError as E;
    let mut seen: std::collections::HashSet<(String, i32)> = std::collections::HashSet::new();
    for l in listeners {
        let name = l.name.trim();
        if name.is_empty() || name.len() > 64 {
            return Err(E::validation(
                "listener name is required and must be at most 64 characters",
            ));
        }
        if l.kind != "inbound-mx" && l.kind != "submission" {
            return Err(E::validation("kind must be 'inbound-mx' or 'submission'"));
        }
        if l.bind.trim().parse::<std::net::IpAddr>().is_err() {
            return Err(E::validation("bind must be a valid IP address"));
        }
        if !(1..=65535).contains(&l.port) {
            return Err(E::validation("port must be between 1 and 65535"));
        }
        let hostname = l.hostname.trim();
        if hostname.is_empty() || hostname.len() > 253 {
            return Err(E::validation(
                "hostname (EHLO) is required and must be at most 253 characters",
            ));
        }
        if l.tls_enabled && (l.tls_cert_path.trim().is_empty() || l.tls_key_path.trim().is_empty())
        {
            return Err(E::validation(
                "tls_cert_path and tls_key_path are required when TLS is enabled",
            ));
        }
        if l.max_message_size < 0 {
            return Err(E::validation("max_message_size must not be negative"));
        }
        if l.kind == "inbound-mx" && l.relay_allowlist.iter().any(|h| !h.trim().is_empty()) {
            return Err(E::validation(
                "an inbound-mx listener must not list relay hosts (it relays only for loopback)",
            ));
        }
        let has_allowed = l.allowed_from_domains.iter().any(|d| !d.trim().is_empty());
        if l.kind != "submission" && has_allowed {
            return Err(E::validation(
                "allowed_from_domains is only valid on a submission listener",
            ));
        }
        for d in &l.allowed_from_domains {
            if !crate::handlers::outbound::is_valid_domain(d) {
                return Err(E::validation(
                    "each allowed_from_domains entry must be a valid domain",
                ));
            }
        }
        if !seen.insert((l.bind.trim().to_string(), l.port)) {
            return Err(E::validation(format!(
                "duplicate listener bind {}:{} on this node",
                l.bind.trim(),
                l.port
            )));
        }
    }
    Ok(())
}

/// Validate an operator-supplied egress identity (spec 008, FR-008): every owned
/// IP parses as an IP address and the proxy endpoint (when set) is `host:port`
/// with a port in range. Ownership-conflict detection is done against the
/// registry in the handler (FR-009).
pub(crate) fn validate_node_egress(
    owned_egress_ips: &[String],
    proxy_endpoint: Option<&str>,
) -> Result<(), iris_core::DomainError> {
    use iris_core::DomainError as E;
    for ip in owned_egress_ips {
        if ip.trim().parse::<std::net::IpAddr>().is_err() {
            return Err(E::validation(format!(
                "owned egress IP '{ip}' is not a valid IP address"
            )));
        }
    }
    if let Some(p) = proxy_endpoint {
        let p = p.trim();
        if !p.is_empty() {
            let (host, port) = p
                .rsplit_once(':')
                .ok_or_else(|| E::validation("proxy_endpoint must be 'host:port'"))?;
            if host.is_empty() {
                return Err(E::validation("proxy_endpoint host must not be empty"));
            }
            match port.parse::<u16>() {
                Ok(n) if n >= 1 => {}
                _ => {
                    return Err(E::validation(
                        "proxy_endpoint port must be between 1 and 65535",
                    ))
                }
            }
        }
    }
    Ok(())
}

/// `GET /cluster/nodes` — all nodes' identity (spec 008, `cluster:read`).
pub async fn list_node_identities(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let svc = s.services()?;
    let Some(registry) = &svc.node_registry else {
        return Err(iris_core::DomainError::conflict(
            "clustering is not enabled on this node; node identity is unavailable",
        )
        .into());
    };
    let nodes = registry.list().await?;
    Ok(Json(json!({
        "data": nodes.iter().map(node_identity_json).collect::<Vec<_>>()
    })))
}

/// `GET /cluster/nodes/{node_id}` — one node's identity (spec 008, `cluster:read`).
pub async fn get_node_identity(
    State(s): State<AppState>,
    u: AuthUser,
    Path(node_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let svc = s.services()?;
    let Some(registry) = &svc.node_registry else {
        return Err(iris_core::DomainError::conflict(
            "clustering is not enabled on this node; node identity is unavailable",
        )
        .into());
    };
    let node = registry
        .get(&node_id)
        .await?
        .ok_or_else(|| iris_core::DomainError::not_found(format!("node '{node_id}' not found")))?;
    Ok(Json(json!({ "data": node_identity_json(&node) })))
}

/// Body for `PUT /cluster/nodes/{node_id}/listeners`.
#[derive(Debug, Deserialize)]
pub struct SetListenersRequest {
    #[serde(default)]
    pub listeners: Vec<ListenerSpec>,
}

/// `PUT /cluster/nodes/{node_id}/listeners` — replace the node's listener set
/// (spec 008 US1, `cluster:write`, leader-only). Preserves listener ids by name.
pub async fn set_node_listeners(
    State(s): State<AppState>,
    u: AuthUser,
    Path(node_id): Path<String>,
    Json(req): Json<SetListenersRequest>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterWrite)?;
    let svc = s.services()?;
    let Some(registry) = &svc.node_registry else {
        return Err(iris_core::DomainError::conflict(
            "clustering is not enabled on this node; node identity is unavailable",
        )
        .into());
    };
    require_leader(svc)?;
    let existing = registry
        .get(&node_id)
        .await?
        .ok_or_else(|| iris_core::DomainError::not_found(format!("node '{node_id}' not found")))?;

    // Build the new set, preserving existing listener ids by name.
    let listeners: Vec<Listener> = req
        .listeners
        .into_iter()
        .map(|spec| {
            let mut l = spec.into_listener();
            if let Some(e) = existing.listeners.iter().find(|e| e.name == l.name) {
                l.id = e.id;
            }
            l
        })
        .collect();
    validate_node_listeners(&listeners)?;

    registry.set_listeners(&node_id, &listeners).await?;
    audit(svc, &u, "cluster_node.listeners", &node_id).await;
    let updated = registry
        .get(&node_id)
        .await?
        .ok_or_else(|| iris_core::DomainError::not_found(format!("node '{node_id}' not found")))?;
    Ok(Json(json!({ "data": node_identity_json(&updated) })))
}

/// Body for `PUT /cluster/nodes/{node_id}/egress`.
#[derive(Debug, Deserialize)]
pub struct SetEgressRequest {
    #[serde(default)]
    pub owned_egress_ips: Vec<String>,
    #[serde(default)]
    pub proxy_endpoint: Option<String>,
}

/// `PUT /cluster/nodes/{node_id}/egress` — set the node's owned egress IPs +
/// proxy endpoint (spec 008 US2, `cluster:write`, leader-only). Rejects an IP
/// already owned by another node (FR-009).
pub async fn set_node_egress(
    State(s): State<AppState>,
    u: AuthUser,
    Path(node_id): Path<String>,
    Json(req): Json<SetEgressRequest>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterWrite)?;
    let svc = s.services()?;
    let Some(registry) = &svc.node_registry else {
        return Err(iris_core::DomainError::conflict(
            "clustering is not enabled on this node; node identity is unavailable",
        )
        .into());
    };
    require_leader(svc)?;
    registry
        .get(&node_id)
        .await?
        .ok_or_else(|| iris_core::DomainError::not_found(format!("node '{node_id}' not found")))?;

    let proxy = req
        .proxy_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    validate_node_egress(&req.owned_egress_ips, proxy)?;

    // Global egress-IP uniqueness (FR-009): reject an IP another node owns.
    for ip in &req.owned_egress_ips {
        if let Some(owner) = registry.owner_of_ip(ip, &node_id).await? {
            return Err(iris_core::DomainError::conflict(format!(
                "egress IP {ip} is already owned by node {owner}"
            ))
            .into());
        }
    }

    registry
        .set_egress(&node_id, &req.owned_egress_ips, proxy)
        .await?;
    audit(svc, &u, "cluster_node.egress", &node_id).await;
    let updated = registry
        .get(&node_id)
        .await?
        .ok_or_else(|| iris_core::DomainError::not_found(format!("node '{node_id}' not found")))?;
    Ok(Json(json!({ "data": node_identity_json(&updated) })))
}

/// Audit a per-node identity write (spec 008 FR-014): actor + node id + what
/// changed, never any secret value.
async fn audit(svc: &crate::state::Services, actor: &AuthUser, action: &str, node_id: &str) {
    let actor_id = Uuid::parse_str(&actor.0.sub).ok();
    crate::audit::record(
        svc.audit.as_ref(),
        iris_core::repo::NewAuditEntry {
            actor_user_id: actor_id,
            actor_email: Some(actor.0.email.clone()),
            action: action.to_string(),
            target_type: Some("cluster_node".into()),
            target_id: Some(node_id.to_string()),
            success: true,
            detail: json!({}),
            request_id: None,
        },
    )
    .await;
}

/// Leader-only health probe for an external load balancer (unauthenticated: it
/// reveals only whether this node is the quorum leader). Returns `200` on the
/// leader and `503` on a follower/learner or when leadership is unknown, so a
/// balancer can route writes (apply is leader-only) to the current leader and
/// re-route automatically on failover.
pub async fn leader_health(State(s): State<AppState>) -> StatusCode {
    match s.services() {
        Ok(svc) if svc.leadership.state().is_leader() => StatusCode::OK,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub async fn cluster_status(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let svc = s.services()?;
    // The base body carries the real cluster membership from this node's Raft
    // metrics (leadership/quorum + per-member reachability); the config-drift
    // and rollout views below are layered on top.
    let mut body = status_json(svc.cluster_enabled, &svc.leadership.cluster_overview());

    // 003 T019/T041/FR-024: surface each registered node's adopted config epoch +
    // checksum and a derived cluster-config state so drift is visible. Best-effort:
    // if a read fails we still return leadership/quorum rather than erroring.
    if let Some(registry) = &svc.node_registry {
        if let Ok(nodes) = registry.list().await {
            // The currently published epoch + policy format every node converges to.
            let (cur_epoch, cur_format) = match svc.policy.applied().await {
                Ok(a) => (a.epoch, a.policy_format),
                Err(_) => (0, 1),
            };
            // Rollout view (003 T045/FR-023): which node holds the restart slot
            // and whether the rollout is halted by a down node.
            let restarting_node = nodes
                .iter()
                .find(|n| n.status == "restarting")
                .map(|n| n.node_id.clone());
            let halted = nodes.iter().any(|n| n.status == "down");

            let rows: Vec<Value> = nodes
                .into_iter()
                .map(|n| {
                    json!({
                        "node_id": n.node_id,
                        "status": n.status,
                        "hostname": n.hostname,
                        "owned_egress_ips": n.owned_egress_ips,
                        "adopted_epoch": n.adopted_epoch,
                        "adopted_checksum": n.adopted_checksum,
                        "policy_format_supported": n.policy_format_supported,
                        "config_state": derive_config_state(&n, cur_epoch, cur_format),
                    })
                })
                .collect();
            body["data"]["config_nodes"] = Value::Array(rows);
            body["data"]["published_epoch"] = json!(cur_epoch);
            body["data"]["policy_format"] = json!(cur_format);
            body["data"]["rollout"] = json!({
                "restarting_node": restarting_node,
                "halted": halted,
            });
        }
    }
    Ok(Json(body))
}

/// Register (or re-register) this node's self-declared identity (003 US2, T023,
/// FR-011/015/016). Leader-only: a follower returns 409 with a leader hint, like
/// config apply. The leader validates egress-IP global uniqueness and persists
/// facts only, then returns the epoch the node must converge to.
pub async fn register_node(
    State(s): State<AppState>,
    u: AuthUser,
    Json(req): Json<RegisterNodeRequest>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterWrite)?;
    let svc = s.services()?;
    let Some(registry) = &svc.node_registry else {
        return Err(iris_core::DomainError::conflict(
            "clustering is not enabled on this node; node registration is unavailable",
        )
        .into());
    };

    // Leader-only write (parity with config apply, FR-015).
    let st = svc.leadership.state();
    if st.role != Role::Leader {
        let hint = st
            .leader_id
            .as_ref()
            .map(|n| format!(" (current leader: {})", n.as_str()))
            .unwrap_or_default();
        return Err(iris_core::DomainError::conflict(format!(
            "this node is not the cluster leader; register on the leader node{hint}"
        ))
        .into());
    }

    let reg = NodeRegistration {
        node_id: req.node_id,
        listeners: req
            .listeners
            .into_iter()
            .map(ListenerSpec::into_listener)
            .collect(),
        hostname: req.hostname,
        spool_data_path: req.spool_paths.data,
        spool_meta_path: req.spool_paths.meta,
        owned_egress_ips: req.owned_egress_ips,
        proxy_endpoint: req.proxy_endpoint.filter(|p| !p.is_empty()),
        policy_format_supported: req.policy_format_supported,
    };

    match iris_cluster::validate_and_register(&**registry, &reg).await? {
        RegisterOutcome::Conflict { ip, owner } => {
            return Err(iris_core::DomainError::conflict(format!(
                "egress IP {ip} is already owned by node {owner}; node flagged conflict"
            ))
            .into());
        }
        RegisterOutcome::Registered => {}
    }

    // Tell the node what to converge to: the currently published epoch + format.
    let applied = svc.policy.applied().await?;
    Ok(Json(json!({
        "accepted": true,
        "target_epoch": applied.epoch,
        "policy_format": applied.policy_format,
    })))
}

/// Derive a node's cluster-config state for the health view (003 T041, FR-024):
/// `conflict` (egress-IP clash) > `incompatible` (binary too old to render the
/// published format) > `in_sync` (at the published epoch) > `catching_up`.
fn derive_config_state(
    n: &iris_core::entity::ClusterNode,
    published_epoch: i64,
    published_format: i32,
) -> &'static str {
    if n.status == "conflict" {
        "conflict"
    } else if n.policy_format_supported < published_format {
        "incompatible"
    } else if n.adopted_epoch >= published_epoch {
        "in_sync"
    } else {
        "catching_up"
    }
}

/// Pending backlog above this is surfaced as active backpressure (T028, FR-007).
const BACKPRESSURE_THRESHOLD: u64 = 10_000;

pub async fn cluster_buffer(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let st = s.services()?.buffer_probe.status().await;
    Ok(Json(json!({
        "data": {
            "pending_count": st.pending_count,
            "oldest_pending_age_seconds": st.oldest_pending_age_seconds,
            // Postgres reachable with a backlog ⇒ actively draining (replaying).
            "draining": st.postgres_reachable && st.pending_count > 0,
            "postgres_reachable": st.postgres_reachable,
            "backpressure_active": st.pending_count > BACKPRESSURE_THRESHOLD,
        }
    })))
}

/// Prometheus text-exposition metrics for the cluster (spec 002-cluster-ha T048):
/// leadership (term/role/quorum) + the durable event backlog + Postgres liveness.
/// RBAC-gated (`cluster:read`) like the other cluster reads — a scraper uses a
/// service token.
pub async fn metrics(State(s): State<AppState>, u: AuthUser) -> Result<String, ApiError> {
    u.require(Permission::ClusterRead)?;
    let svc = s.services()?;
    let st = svc.leadership.state();
    let buf = svc.buffer_probe.status().await;
    let b = |x: bool| u8::from(x);
    Ok(format!(
        "# HELP iris_cluster_term Current Raft term.\n\
         # TYPE iris_cluster_term gauge\n\
         iris_cluster_term {term}\n\
         # HELP iris_cluster_is_leader 1 if this node is the quorum-backed leader.\n\
         # TYPE iris_cluster_is_leader gauge\n\
         iris_cluster_is_leader {leader}\n\
         # HELP iris_cluster_has_quorum 1 if the cluster currently has quorum.\n\
         # TYPE iris_cluster_has_quorum gauge\n\
         iris_cluster_has_quorum {quorum}\n\
         # HELP iris_cluster_enabled 1 if clustering is enabled.\n\
         # TYPE iris_cluster_enabled gauge\n\
         iris_cluster_enabled {enabled}\n\
         # HELP iris_buffer_pending_events Unacked ingest events buffered in Valkey.\n\
         # TYPE iris_buffer_pending_events gauge\n\
         iris_buffer_pending_events {pending}\n\
         # HELP iris_buffer_oldest_pending_age_seconds Age of the oldest unacked event.\n\
         # TYPE iris_buffer_oldest_pending_age_seconds gauge\n\
         iris_buffer_oldest_pending_age_seconds {age}\n\
         # HELP iris_postgres_reachable 1 if Postgres answered a liveness check.\n\
         # TYPE iris_postgres_reachable gauge\n\
         iris_postgres_reachable {pg}\n",
        term = st.term.get(),
        leader = b(st.is_leader()),
        quorum = b(st.has_quorum),
        enabled = b(svc.cluster_enabled),
        pending = buf.pending_count,
        age = buf.oldest_pending_age_seconds.unwrap_or(0),
        pg = b(buf.postgres_reachable),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iris_cluster::{MemberHealth, NodeId, Term};

    #[test]
    fn status_json_maps_a_quorum_leader_with_members() {
        let ov = ClusterOverview {
            term: Term::new(3),
            leader_id: Some(NodeId::new("iris-1")),
            has_quorum: true,
            members: vec![
                MemberHealth {
                    node_id: NodeId::new("iris-1"),
                    is_voter: true,
                    is_leader: true,
                    reachable: Some(true),
                },
                MemberHealth {
                    node_id: NodeId::new("iris-2"),
                    is_voter: true,
                    is_leader: false,
                    reachable: Some(false),
                },
            ],
        };
        let v = status_json(true, &ov);
        let d = &v["data"];
        assert_eq!(d["enabled"], true);
        assert_eq!(d["leader_id"], "iris-1");
        assert_eq!(d["term"], 3);
        assert_eq!(d["has_quorum"], true);
        assert_eq!(d["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(d["nodes"][0]["role"], "leader");
        assert_eq!(d["nodes"][0]["healthy"], true);
        // The follower the leader cannot replicate to is reported unhealthy.
        assert_eq!(d["nodes"][1]["role"], "follower");
        assert_eq!(d["nodes"][1]["healthy"], false);
    }

    #[test]
    fn status_json_maps_a_follower_without_quorum() {
        let ov = ClusterOverview {
            term: Term::new(4),
            leader_id: None,
            has_quorum: false,
            members: vec![MemberHealth {
                node_id: NodeId::new("iris-2"),
                is_voter: true,
                is_leader: false,
                reachable: Some(true),
            }],
        };
        let v = status_json(true, &ov);
        let d = &v["data"];
        assert_eq!(d["leader_id"], Value::Null);
        assert_eq!(d["has_quorum"], false);
        assert_eq!(d["nodes"][0]["role"], "follower");
    }

    fn node(status: &str, adopted: i64, fmt: i32) -> iris_core::entity::ClusterNode {
        iris_core::entity::ClusterNode {
            node_id: "n".into(),
            status: status.into(),
            listeners: vec![],
            hostname: String::new(),
            spool_data_path: String::new(),
            spool_meta_path: String::new(),
            owned_egress_ips: vec![],
            proxy_endpoint: None,
            adopted_epoch: adopted,
            adopted_checksum: String::new(),
            policy_format_supported: fmt,
            last_seen: chrono::Utc::now(),
        }
    }

    #[test]
    fn config_state_derivation_covers_all_four_states() {
        // Published: epoch 5, format 1.
        assert_eq!(derive_config_state(&node("active", 5, 1), 5, 1), "in_sync");
        assert_eq!(
            derive_config_state(&node("catching_up", 3, 1), 5, 1),
            "catching_up"
        );
        // Binary too old for the published policy format (T038/D3).
        assert_eq!(
            derive_config_state(&node("catching_up", 5, 1), 5, 2),
            "incompatible"
        );
        // Conflict wins over everything (T022/FR-015).
        assert_eq!(
            derive_config_state(&node("conflict", 5, 1), 5, 1),
            "conflict"
        );
    }

    // ---- Spec 008: per-node identity boundary validation ----

    fn listener(name: &str, kind: &str, bind: &str, port: i32) -> Listener {
        Listener {
            id: Uuid::new_v4(),
            name: name.into(),
            kind: kind.into(),
            bind: bind.into(),
            port,
            hostname: "mx.example.com".into(),
            relay_allowlist: vec![],
            tls_enabled: false,
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            require_auth: false,
            max_message_size: 0,
            allowed_from_domains: vec![],
            enabled: true,
        }
    }

    #[test]
    fn valid_listener_set_passes() {
        let ls = vec![
            listener("mx", "inbound-mx", "185.0.113.1", 25),
            listener("submit", "submission", "10.0.0.1", 587),
        ];
        assert!(validate_node_listeners(&ls).is_ok());
    }

    #[test]
    fn listener_bad_bind_ip_rejected() {
        let ls = vec![listener("mx", "inbound-mx", "not-an-ip", 25)];
        assert!(validate_node_listeners(&ls).is_err());
    }

    #[test]
    fn listener_bad_port_rejected() {
        let ls = vec![listener("mx", "inbound-mx", "10.0.0.1", 70000)];
        assert!(validate_node_listeners(&ls).is_err());
    }

    #[test]
    fn listener_unknown_kind_rejected() {
        let ls = vec![listener("x", "relay", "10.0.0.1", 25)];
        assert!(validate_node_listeners(&ls).is_err());
    }

    #[test]
    fn listener_empty_name_rejected() {
        let ls = vec![listener("", "inbound-mx", "10.0.0.1", 25)];
        assert!(validate_node_listeners(&ls).is_err());
    }

    #[test]
    fn listener_duplicate_bind_port_rejected() {
        let ls = vec![
            listener("a", "inbound-mx", "10.0.0.1", 25),
            listener("b", "inbound-mx", "10.0.0.1", 25),
        ];
        assert!(validate_node_listeners(&ls).is_err());
    }

    #[test]
    fn listener_tls_requires_cert_and_key() {
        let mut l = listener("submit", "submission", "10.0.0.1", 587);
        l.tls_enabled = true;
        assert!(validate_node_listeners(std::slice::from_ref(&l)).is_err());
        l.tls_cert_path = "/etc/iris/tls/x.crt".into();
        l.tls_key_path = "/etc/iris/tls/x.key".into();
        assert!(validate_node_listeners(&[l]).is_ok());
    }

    #[test]
    fn listener_allowed_from_only_on_submission() {
        let mut l = listener("mx", "inbound-mx", "10.0.0.1", 25);
        l.allowed_from_domains = vec!["example.com".into()];
        assert!(validate_node_listeners(&[l]).is_err());
    }

    #[test]
    fn egress_valid_passes() {
        assert!(validate_node_egress(&["185.0.113.9".into()], Some("10.0.0.2:5000")).is_ok());
        assert!(validate_node_egress(&[], None).is_ok());
    }

    #[test]
    fn egress_bad_ip_rejected() {
        assert!(validate_node_egress(&["nope".into()], None).is_err());
    }

    #[test]
    fn egress_bad_proxy_rejected() {
        assert!(validate_node_egress(&[], Some("no-port")).is_err());
        assert!(validate_node_egress(&[], Some("10.0.0.2:0")).is_err());
        assert!(validate_node_egress(&[], Some(":5000")).is_err());
    }
}
