//! Cluster-health endpoints (spec 002-cluster-ha US6): read-only views of
//! leadership/quorum (`/cluster/status`) and the event-sync backlog
//! (`/cluster/buffer`), gated by `cluster:read`. See contracts/cluster-api.yaml.

use axum::extract::State;
use axum::Json;
use iris_cluster::ClusterOverview;
use iris_core::Permission;
use serde_json::{json, Value};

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

pub async fn cluster_status(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let svc = s.services()?;
    Ok(Json(status_json(
        svc.cluster_enabled,
        &svc.leadership.cluster_overview(),
    )))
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
}
