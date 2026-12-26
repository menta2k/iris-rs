//! Spec 008 (consolidation) — contract tests for the per-node cluster surface
//! that survives consolidation: GET node listing/one (for the scope/owner
//! dropdowns) and PUT the node's kumo-proxy endpoint. Per-node listeners and
//! egress IP ownership now live on the shared Listeners/VMTAs resources, not
//! here. Uses the cluster-mode harness (registry enabled). Requires dev
//! Postgres; skips if unreachable.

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
    assert_eq!(me["node_id"], "iris-1");
    assert_eq!(me["proxy_endpoint"], "10.70.0.31:5000");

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
async fn put_proxy_happy_and_invalid() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    register(&h, &t, "iris-1", "203.0.113.5", "10.70.0.31").await;

    // Happy path: point the node at a new kumo-proxy endpoint.
    let body = json!({ "proxy_endpoint": "10.70.0.31:5050" });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/proxy",
            Some(&t),
            Some(body),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["data"]["proxy_endpoint"], "10.70.0.31:5050");

    // Clearing it (empty) is allowed.
    let clear = json!({ "proxy_endpoint": "" });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/proxy",
            Some(&t),
            Some(clear),
        )
        .await;
    assert_eq!(s, 200, "{b}");
    assert!(b["data"]["proxy_endpoint"].is_null());

    // Invalid endpoint (no port) → 400.
    let bad = json!({ "proxy_endpoint": "not-a-host-port" });
    let (s, _b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/proxy",
            Some(&t),
            Some(bad),
        )
        .await;
    assert_eq!(s, 400);

    // Unknown node → 404.
    let ok = json!({ "proxy_endpoint": "10.0.0.9:5000" });
    let (s, _b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/ghost/proxy",
            Some(&t),
            Some(ok),
        )
        .await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn put_proxy_on_a_follower_is_refused() {
    let Some(h) = Harness::setup_cluster_with_leadership(std::sync::Arc::new(FakeFollower)).await
    else {
        return;
    };
    let t = h.owner_token().await;
    let body = json!({ "proxy_endpoint": "10.0.0.9:5000" });
    let (s, b) = h
        .request(
            "PUT",
            "/api/v1/cluster/nodes/iris-1/proxy",
            Some(&t),
            Some(body),
        )
        .await;
    assert_eq!(s, 409, "a follower must refuse identity writes: {b}");
}

#[tokio::test]
async fn scope_and_owner_round_trip_and_reject_unknown_nodes() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    register(&h, &t, "iris-1", "203.0.113.5", "10.70.0.31").await;

    let cases = [
        (
            "/api/v1/listeners",
            "node_id",
            json!({ "name": "sub", "port": 587, "hostname": "smtp.example.com" }),
        ),
        (
            "/api/v1/vmtas",
            "owner_node",
            json!({ "name": "v1", "ip_address": "203.0.113.5", "ehlo_domain": "v1.example.com" }),
        ),
    ];
    for (path, field, base) in cases {
        let with = |node: &str| {
            let mut b = base.clone();
            b[field] = json!(node);
            b
        };
        let (s, b) = h
            .request("POST", path, Some(&t), Some(with("iris-typo")))
            .await;
        assert_eq!(s, 400, "{path}: unknown node must be rejected: {b}");

        let (s, b) = h
            .request("POST", path, Some(&t), Some(with("iris-1")))
            .await;
        assert_eq!(s, 201, "{path}: {b}");
        assert_eq!(b["data"][field], "iris-1");

        // Clearing the scope on edit goes back to unscoped.
        let one = format!("{path}/{}", b["data"]["id"].as_str().unwrap());
        let (s, b) = h
            .request("PATCH", &one, Some(&t), Some(with("iris-typo")))
            .await;
        assert_eq!(s, 400, "{path}: {b}");
        let (s, b) = h.request("PATCH", &one, Some(&t), Some(with(""))).await;
        assert_eq!(s, 200, "{path}: {b}");
        assert!(b["data"][field].is_null(), "{b}");
    }
}
