//! Cluster-health endpoints (spec 002-cluster-ha US6): read-only views of
//! leadership/quorum (`/cluster/status`) and the event-sync backlog
//! (`/cluster/buffer`), gated by `cluster:read`. See contracts/cluster-api.yaml.

use axum::extract::State;
use axum::Json;
use iris_cluster::{LeadershipState, Role};
use iris_core::Permission;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

fn role_str(role: Role) -> &'static str {
    match role {
        Role::Leader => "leader",
        Role::Follower => "follower",
        Role::Learner => "learner",
    }
}

/// Pure mapping of a leadership view to the `ClusterStatus` response body, so it
/// is unit-testable without an HTTP stack or a running cluster.
fn status_json(enabled: bool, st: &LeadershipState) -> Value {
    json!({
        "data": {
            "enabled": enabled,
            "leader_id": st.leader_id.as_ref().map(|n| n.as_str().to_string()),
            "term": st.term.get(),
            "has_quorum": st.has_quorum,
            "nodes": [
                {
                    "node_id": st.node_id.as_str(),
                    "role": role_str(st.role),
                    "membership_status": "voting",
                    "healthy": true,
                }
            ],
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
        &svc.leadership.state(),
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
    use iris_cluster::{NodeId, Term};

    #[test]
    fn status_json_maps_a_quorum_leader() {
        let st = LeadershipState {
            node_id: NodeId::new("iris-1"),
            role: Role::Leader,
            term: Term::new(3),
            leader_id: Some(NodeId::new("iris-1")),
            has_quorum: true,
        };
        let v = status_json(true, &st);
        let d = &v["data"];
        assert_eq!(d["enabled"], true);
        assert_eq!(d["leader_id"], "iris-1");
        assert_eq!(d["term"], 3);
        assert_eq!(d["has_quorum"], true);
        assert_eq!(d["nodes"][0]["role"], "leader");
    }

    #[test]
    fn status_json_maps_a_follower_without_quorum() {
        let st = LeadershipState {
            node_id: NodeId::new("iris-2"),
            role: Role::Follower,
            term: Term::new(4),
            leader_id: None,
            has_quorum: false,
        };
        let v = status_json(true, &st);
        let d = &v["data"];
        assert_eq!(d["leader_id"], Value::Null);
        assert_eq!(d["has_quorum"], false);
        assert_eq!(d["nodes"][0]["role"], "follower");
    }
}
