//! Cluster-health endpoints (spec 002-cluster-ha US6): read-only views of
//! leadership/quorum (`/cluster/status`) and the event-sync backlog
//! (`/cluster/buffer`), gated by `cluster:read`. See contracts/cluster-api.yaml.

use axum::extract::State;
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
}
