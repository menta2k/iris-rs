//! Spec 008 (T003/T008/T016) — contract tests for operator-managed per-node
//! cluster identity: GET listing/one, PUT listeners, PUT egress. Uses the
//! cluster-mode harness (registry enabled). Requires dev Postgres; skips if
//! unreachable.

use crate::support::Harness;
use serde_json::{json, Value};

/// A non-leader leadership view, for the leader-only write tests.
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

fn registration(node_id: &str, ip: &str, bind: &str) -> Value {
    json!({
        "node_id": node_id,
        "listeners": [{ "name": "mx", "kind": "inbound-mx", "bind": bind, "port": 2525, "hostname": "mx.example.com" }],
        "hostname": format!("{node_id}.example.com"),
        "spool_paths": { "data": "/var/spool/kumomta/data", "meta": "/var/spool/kumomta/meta" },
        "owned_egress_ips": [ip],
        "proxy_endpoint": format!("{bind}:5000"),
        "policy_format_supported": 1
    })
}

async fn register(h: &Harness, token: &str, node_id: &str, ip: &str, bind: &str) {
    let (s, b) = h
        .request(
            "POST",
            "/api/v1/cluster/nodes/register",
            Some(token),
            Some(registration(node_id, ip, bind)),
        )
        .await;
    assert_eq!(s, 200, "registration must succeed: {b}");
}

#[tokio::test]
async fn list_and_get_identity_are_rbac_gated() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    // Unauthenticated → 401.
    let (s, _b) = h.request("GET", "/api/v1/cluster/nodes", None, None).await;
    assert_eq!(s, 401);

    let t = h.owner_token().await;
    register(&h, &t, "iris-1", "203.0.113.5", "10.70.0.31").await;

    let (s, body) = h
        .request("GET", "/api/v1/cluster/nodes", Some(&t), None)
        .await;
    assert_eq!(s, 200, "{body}");
    let nodes = body["data"].as_array().unwrap();
    let me = nodes.iter().find(|n| n["node_id"] == "iris-1").unwrap();
    assert_eq!(me["owned_egress_ips"][0], "203.0.113.5");
    assert_eq!(me["listeners"][0]["bind"], "10.70.0.31");

    // GET one.
    let (s, body) = h
        .request("GET", "/api/v1/cluster/nodes/iris-1", Some(&t), None)
        .await;
    assert_eq!(s, 200, "{body}");
    assert_eq!(body["data"]["node_id"], "iris-1");

    // Unknown node → 404.
    let (s, _b) = h
        .request("GET", "/api/v1/cluster/nodes/nope", Some(&t), None)
        .await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn put_listeners_happy_and_invalid() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    register(&h, &t, "iris-1", "203.0.113.5", "10.70.0.31").await;

    // Happy path: replace with a submission listener.
    let body = json!({
        "listeners": [
            { "name": "submit", "kind": "submission", "bind": "10.1.111.81", "port": 587, "hostname": "submit.example.com", "require_auth": true }
        ]
    });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/listeners",
            Some(&t),
            Some(body),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["data"]["listeners"][0]["name"], "submit");
    assert_eq!(b["data"]["listeners"][0]["port"], 587);

    // Invalid bind → 400.
    let bad = json!({ "listeners": [{ "name": "x", "kind": "inbound-mx", "bind": "not-an-ip", "port": 25, "hostname": "h.example.com" }] });
    let (s, _b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/listeners",
            Some(&t),
            Some(bad),
        )
        .await;
    assert_eq!(s, 400);

    // Unknown node → 404.
    let ok = json!({ "listeners": [] });
    let (s, _b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/ghost/listeners",
            Some(&t),
            Some(ok),
        )
        .await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn put_listeners_on_a_follower_is_refused() {
    let Some(h) = Harness::setup_cluster_with_leadership(std::sync::Arc::new(FakeFollower)).await
    else {
        return;
    };
    let t = h.owner_token().await;
    let body = json!({ "listeners": [] });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/listeners",
            Some(&t),
            Some(body),
        )
        .await;
    assert_eq!(s, 409, "a follower must refuse identity writes: {b}");
}

#[tokio::test]
async fn put_egress_happy_conflict_and_invalid() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    register(&h, &t, "iris-1", "203.0.113.5", "10.70.0.31").await;
    register(&h, &t, "iris-2", "203.0.113.6", "10.70.0.32").await;

    // Happy path: iris-2 sets a fresh egress IP + proxy endpoint.
    let body = json!({ "owned_egress_ips": ["203.0.113.20"], "proxy_endpoint": "10.70.0.32:5000" });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-2/egress",
            Some(&t),
            Some(body),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["data"]["owned_egress_ips"][0], "203.0.113.20");
    assert_eq!(b["data"]["proxy_endpoint"], "10.70.0.32:5000");

    // Conflict: iris-2 claims an IP iris-1 already owns → 409 naming the owner.
    let dup = json!({ "owned_egress_ips": ["203.0.113.5"] });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-2/egress",
            Some(&t),
            Some(dup),
        )
        .await;
    assert_eq!(s, 409, "claiming an owned egress IP must conflict: {b}");
    assert!(
        b["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("iris-1"),
        "conflict names the owning node: {b}"
    );

    // Invalid IP → 400.
    let bad = json!({ "owned_egress_ips": ["nope"] });
    let (s, _b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-2/egress",
            Some(&t),
            Some(bad),
        )
        .await;
    assert_eq!(s, 400);
}
