//! Spec 021 — routes between nodes: the list, Self Test and the preview.

use iris_core::proxy_route::{ProxyRouteRepository, RouteCheck, RouteState};
use serde_json::{json, Value};

use crate::support::Harness;

const NODES: &str = r#"INSERT INTO cluster_nodes (node_id, status, hostname, spool_paths, proxy_endpoint)
     VALUES ('n1', 'active', 'n1.test', '{"data": "/d", "meta": "/m"}', '10.0.0.1:5000'), ('n2', 'active', 'n2.test', '{"data": "/d", "meta": "/m"}', NULL)"#;
const VMTAS: &str = "INSERT INTO vmtas (name, ip_address, ehlo_domain, owner_node)
     VALUES ('a', '192.0.2.1', 'a.test', 'n1'), ('b', '192.0.2.2', 'b.test', 'n2')";

async fn data(h: &Harness, t: &str, method: &str, path: &str) -> Value {
    let uri = format!("/api/v1{path}");
    let (status, body) = h.request(method, &uri, Some(t), None).await;
    assert_eq!(status.as_u16(), 200, "{path}: {body}");
    body
}

/// Status, target and hint of the checks in the group.
async fn routing(h: &Harness, t: &str) -> Vec<(String, String, String)> {
    let body = data(h, t, "POST", "/tools/self-test").await;
    let groups = body["data"]["groups"].as_array().unwrap();
    let group = groups.iter().find(|g| g["category"] == "routing").unwrap();
    let text = |r: &Value, name: &str| r[name].as_str().unwrap_or_default().to_string();
    let results = group["results"].as_array().unwrap();
    results
        .iter()
        .map(|r| (text(r, "status"), text(r, "target_label"), text(r, "hint")))
        .collect()
}

async fn report(h: &Harness, node: &str, state: RouteState) {
    let check = RouteCheck {
        ip: "192.0.2.1".into(),
        owner_node: Some("n1".into()),
        endpoint: (node != "n1").then(|| "10.0.0.1:5000".into()),
        state,
        detail: "as reported".into(),
        in_use: true,
    };
    let repo = iris_db::PgProxyRouteRepository::new(h.db.pool().clone());
    repo.report(node, &[check]).await.unwrap();
}

#[tokio::test]
async fn a_node_without_a_proxy_is_noticed_everywhere() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(NODES).await;
    h.exec(VMTAS).await;

    let list = data(&h, &t, "GET", "/cluster/proxy-routes").await;
    let rows = list["data"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    let broken = rows
        .iter()
        .find(|r| r["node_id"] == "n1" && r["ip"] == "192.0.2.2")
        .unwrap();
    assert_eq!(broken["state"], "no_proxy");
    assert_eq!(broken["level"], "failed");
    assert_eq!(broken["endpoint"], Value::Null);
    assert!(broken["advice"]
        .as_str()
        .unwrap()
        .contains("iris proxy install"));

    let preview = data(&h, &t, "GET", "/kumo-config/preview").await;
    let problems = preview["route_problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1);
    assert!(problems[0]
        .as_str()
        .unwrap()
        .contains("n2 has no proxy endpoint"));

    // n1 → n2 fails; nothing is known about the others.
    let checks = routing(&h, &t).await;
    let states: Vec<_> = checks
        .iter()
        .map(|c| (c.0.as_str(), c.1.as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("unknown", "n1 (own addresses)"),
            ("fail", "n1 → n2"),
            ("unknown", "n2 → proxy of n1 (10.0.0.1:5000)"),
            ("unknown", "n2 (own addresses)"),
        ]
    );

    report(&h, "n1", RouteState::Works).await;
    report(&h, "n2", RouteState::AddressMissing).await;
    let checks = routing(&h, &t).await;
    assert_eq!((checks[0].0.as_str(), checks[0].2.as_str()), ("pass", ""));
    assert_eq!(checks[2].0, "fail");
    assert!(
        checks[2].2.contains("network interface of n1"),
        "{}",
        checks[2].2
    );
}

#[tokio::test]
async fn self_test_judges_what_is_applied_and_the_preview_what_will_be() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(NODES).await;
    // Applied without any address; n2 needs a proxy for the new one.
    let applied = iris_core::ConfigSnapshot {
        node_scoped: true,
        ..Default::default()
    };
    let applied = serde_json::to_string(&applied).unwrap();
    h.exec(&format!("UPDATE config_state SET snapshot = '{applied}'"))
        .await;
    h.exec(VMTAS).await;
    assert!(routing(&h, &t).await.is_empty());
    let list = data(&h, &t, "GET", "/cluster/proxy-routes").await;
    assert_eq!(list["data"], json!([]));
    let preview = data(&h, &t, "GET", "/kumo-config/preview").await;
    assert_eq!(preview["route_problems"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn routes_need_a_cluster_and_the_permission() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(VMTAS).await;
    let list = data(&h, &t, "GET", "/cluster/proxy-routes").await;
    assert_eq!(list["data"], json!([]));
    let preview = data(&h, &t, "GET", "/kumo-config/preview").await;
    assert_eq!(preview["route_problems"], json!([]));
    let other = h.token_with("vmta:read").await;
    let uri = "/api/v1/cluster/proxy-routes";
    let (status, _) = h.request("GET", uri, Some(&other), None).await;
    assert_eq!(status.as_u16(), 403);
}
