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
            "oldest_pending_age_seconds": null,
            // Postgres reachable with a backlog ⇒ actively draining (replaying).
            "draining": st.postgres_reachable && st.pending_count > 0,
            "postgres_reachable": st.postgres_reachable,
            "backpressure_active": st.pending_count > BACKPRESSURE_THRESHOLD,
        }
    })))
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
