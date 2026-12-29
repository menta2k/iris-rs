//! T043 [US6] — contract tests for the cluster read endpoints, and T037 [US4] —
//! single-node parity: config apply succeeds under the permanent-leader shim.
//! The harness runs cluster-disabled (shim leadership), exercising the
//! single-node path. Requires dev Postgres; skips if unreachable.

use axum::body::{to_bytes, Body};
use axum::http::Request;
use tower::ServiceExt;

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

/// Load balancers read the status, others the text.
#[tokio::test]
async fn leader_health_answers_yes_or_no_in_plain_text() {
    let Some(leader) = Harness::setup().await else {
        return;
    };
    let follower = Harness::setup_with_leadership(std::sync::Arc::new(FakeFollower));
    let follower = follower.await.unwrap();
    for (h, status, text) in [(leader, 200, "YES"), (follower, 503, "NO")] {
        let request = Request::get("/api/v1/cluster/leader-health");
        let request = request.body(Body::empty()).unwrap();
        let response = h.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        let kind = response.headers()["content-type"].to_str().unwrap();
        assert!(kind.starts_with("text/plain"), "{kind}");
        let body = to_bytes(response.into_body(), 100).await.unwrap();
        assert_eq!(body, text);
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

// ---- T020 [US2] node-registration contract (contracts/node-registration.md) ----

fn registration(node_id: &str, ip: &str) -> serde_json::Value {
    serde_json::json!({
        "node_id": node_id,
        "listeners": [{ "bind": "10.70.0.31", "port": 2525, "role": "mx.example.com" }],
        "hostname": format!("{node_id}.example.com"),
        "spool_paths": { "data": "/var/spool/kumomta/data", "meta": "/var/spool/kumomta/meta" },
        "owned_egress_ips": [ip],
        "proxy_endpoint": "10.70.0.31:5000",
        "policy_format_supported": 1,
        // Operator intent — MUST be ignored, never persisted (FR-016).
        "pool": "pool-a",
        "routing": { "match": "example.com" }
    })
}

#[tokio::test]
async fn register_requires_cluster_write_rbac() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let (status, _b) = h
        .request(
            "POST",
            "/api/v1/cluster/nodes/register",
            None,
            Some(registration("iris-1", "203.0.113.5")),
        )
        .await;
    assert_eq!(status, 401, "registration requires authentication");
}

#[tokio::test]
async fn leader_accepts_registration_and_ignores_intent_fields() {
    // T020.1/.4: the shim leader accepts, upserts facts, returns the target epoch,
    // and silently drops the pool/routing intent fields.
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/cluster/nodes/register",
            Some(&t),
            Some(registration("iris-1", "203.0.113.5")),
        )
        .await;
    assert_eq!(status, 200, "leader must accept registration: {body}");
    assert_eq!(body["accepted"], true);
    assert!(
        body["target_epoch"].is_number(),
        "returns target epoch: {body}"
    );
    assert_eq!(body["policy_format"], 1);

    // The facts are visible in /cluster/status, intent is nowhere.
    let (_s, status_body) = h
        .request("GET", "/api/v1/cluster/status", Some(&t), None)
        .await;
    let nodes = status_body["data"]["config_nodes"].as_array().unwrap();
    let me = nodes.iter().find(|n| n["node_id"] == "iris-1").unwrap();
    assert_eq!(me["status"], "catching_up");
    assert!(
        status_body.to_string().find("pool-a").is_none(),
        "intent not persisted"
    );
}

#[tokio::test]
async fn registration_on_a_follower_is_refused() {
    // T020.2: a follower returns 409 with a leader hint; nothing written.
    let Some(h) = Harness::setup_cluster_with_leadership(std::sync::Arc::new(FakeFollower)).await
    else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/cluster/nodes/register",
            Some(&t),
            Some(registration("iris-2", "203.0.113.6")),
        )
        .await;
    assert_eq!(status, 409, "a follower must refuse registration: {body}");
}

#[tokio::test]
async fn second_node_claiming_an_owned_ip_conflicts() {
    // T020.3: the same egress IP owned by two nodes → 409 conflict.
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    let (s1, _b) = h
        .request(
            "POST",
            "/api/v1/cluster/nodes/register",
            Some(&t),
            Some(registration("iris-1", "203.0.113.9")),
        )
        .await;
    assert_eq!(s1, 200);
    let (s2, body) = h
        .request(
            "POST",
            "/api/v1/cluster/nodes/register",
            Some(&t),
            Some(registration("iris-2", "203.0.113.9")),
        )
        .await;
    assert_eq!(s2, 409, "claiming an owned egress IP must conflict: {body}");
}

#[tokio::test]
async fn single_node_parity_no_cluster_propagation_observable() {
    // T048 [FR-028/SC-008]: with clustering OFF, apply still renders+records+
    // installs INLINE (status "applied", not "published"), and /cluster/status
    // exposes no reconcile/registry/rollout surface (no config_nodes, no rollout).
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200, "single-node apply must succeed inline: {body}");
    assert_eq!(
        body["status"], "applied",
        "inline apply, not cluster publish"
    );

    let (_s, sbody) = h
        .request("GET", "/api/v1/cluster/status", Some(&t), None)
        .await;
    assert_eq!(sbody["data"]["enabled"], false);
    assert!(
        sbody["data"]["config_nodes"].is_null(),
        "no per-node registry surface in single-node mode: {sbody}"
    );
    assert!(
        sbody["data"]["rollout"].is_null(),
        "no rollout surface in single-node mode: {sbody}"
    );
}

#[tokio::test]
async fn cluster_apply_publishes_and_advances_epoch() {
    // T011 [US1]: in cluster mode the leader's apply is a PUBLISH — it records a
    // new config_state epoch (the shared source of truth) and returns
    // status:"published" WITHOUT installing to kumod inline; the published epoch
    // is then visible in /cluster/status.
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;

    let (before_s, before_b) = h
        .request("GET", "/api/v1/cluster/status", Some(&t), None)
        .await;
    assert_eq!(before_s, 200);
    let before_epoch = before_b["data"]["published_epoch"].as_i64().unwrap_or(0);

    let (status, body) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200, "leader apply should publish: {body}");
    assert_eq!(
        body["status"], "published",
        "cluster apply publishes, not inline-applies"
    );
    let pub_epoch = body["epoch"].as_i64().expect("publish returns an epoch");
    assert!(pub_epoch > before_epoch, "publish advanced the epoch");

    let (_s, after_b) = h
        .request("GET", "/api/v1/cluster/status", Some(&t), None)
        .await;
    assert_eq!(
        after_b["data"]["published_epoch"].as_i64().unwrap(),
        pub_epoch
    );
}
