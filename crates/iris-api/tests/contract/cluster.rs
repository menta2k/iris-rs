//! T043 [US6] — contract tests for the cluster read endpoints, and T037 [US4] —
//! single-node parity: config apply succeeds under the permanent-leader shim.
//! The harness runs cluster-disabled (shim leadership), exercising the
//! single-node path. Requires dev Postgres; skips if unreachable.

use crate::support::Harness;

#[tokio::test]
async fn cluster_status_is_rbac_gated_and_reports_the_shim_leader() {
    let Some(h) = Harness::setup().await else {
        return;
    };

    // Unauthenticated → 401.
    let (status, _b) = h.request("GET", "/api/v1/cluster/status", None, None).await;
    assert_eq!(status, 401);

    let t = h.owner_token().await;
    let (status, body) = h
        .request("GET", "/api/v1/cluster/status", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    let d = &body["data"];
    assert_eq!(d["enabled"], false, "test harness runs single-node");
    assert_eq!(d["has_quorum"], true);
    assert_eq!(d["leader_id"], "iris-test");
    assert_eq!(d["nodes"][0]["role"], "leader");
}

#[tokio::test]
async fn cluster_buffer_is_rbac_gated_and_reports_a_healthy_baseline() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let (status, _b) = h.request("GET", "/api/v1/cluster/buffer", None, None).await;
    assert_eq!(status, 401);

    let t = h.owner_token().await;
    let (status, body) = h
        .request("GET", "/api/v1/cluster/buffer", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    let d = &body["data"];
    assert_eq!(d["pending_count"], 0);
    assert_eq!(d["postgres_reachable"], true);
    assert_eq!(d["backpressure_active"], false);
}

#[tokio::test]
async fn single_node_apply_is_allowed_by_the_shim() {
    // T037: in single-node mode the permanent-leader shim is always the
    // quorum-backed leader, so the apply gate grants and config apply succeeds
    // (the epoch CAS on config_state advances trivially) — parity with the
    // pre-cluster behavior.
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200, "single-node apply must succeed: {body}");
    assert_eq!(body["status"], "applied");
}

#[tokio::test]
async fn metrics_endpoint_is_rbac_gated_and_served() {
    // T048: Prometheus /metrics is gated by cluster:read (a scraper uses a token).
    let Some(h) = Harness::setup().await else {
        return;
    };
    let (status, _b) = h.request("GET", "/api/v1/metrics", None, None).await;
    assert_eq!(status, 401, "metrics requires auth");

    let t = h.owner_token().await;
    let (status, _b) = h.request("GET", "/api/v1/metrics", Some(&t), None).await;
    assert_eq!(status, 200, "metrics served to an authorized caller");
}

/// A non-leader leadership view, for the fencing test.
struct FakeFollower;
impl iris_cluster::Leadership for FakeFollower {
    fn state(&self) -> iris_cluster::LeadershipState {
        iris_cluster::LeadershipState {
            node_id: iris_cluster::NodeId::new("iris-2"),
            role: iris_cluster::Role::Follower,
            term: iris_cluster::Term::new(5),
            leader_id: Some(iris_cluster::NodeId::new("iris-1")),
            has_quorum: true,
        }
    }
}

#[tokio::test]
async fn apply_is_refused_on_a_non_leader() {
    // T031 [US3] / FR-008: a node that is not the quorum-backed leader refuses
    // config apply (409 Conflict). The happy path is covered by
    // `single_node_apply_is_allowed_by_the_shim`.
    let Some(h) = Harness::setup_with_leadership(std::sync::Arc::new(FakeFollower)).await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 409, "a follower must refuse config apply: {body}");
}
