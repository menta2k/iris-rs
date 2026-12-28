//! Spec 022 — KumoMTA, rspamd and kumo-proxy per node: for the dashboard and in Self Test.

use iris_core::node_services::{
    MtaState, NodeServices, NodeServicesRepository, PolicyUse, RestartWay, RspamdState,
};
use serde_json::Value;

use crate::support::Harness;

const NODES: &str = r#"INSERT INTO cluster_nodes (node_id, status, hostname, spool_paths, proxy_endpoint)
     VALUES ('n1', 'active', 'n1.test', '{"data": "/d", "meta": "/m"}', NULL), ('n2', 'active', 'n2.test', '{"data": "/d", "meta": "/m"}', NULL)"#;
const VMTA: &str = "INSERT INTO vmtas (name, ip_address, ehlo_domain, owner_node)
     VALUES ('a', '192.0.2.1', 'a.test', 'n1')";
const SCANNED: &str = "INSERT INTO inbound_routes (domain, type, spam_scan, enabled)
     VALUES ('in.test', 'maildir', 'tag', true)";

async fn data(h: &Harness, t: &str, method: &str, path: &str) -> Value {
    let uri = format!("/api/v1{path}");
    let (status, body) = h.request(method, &uri, Some(t), None).await;
    assert_eq!(status.as_u16(), 200, "{path}: {body}");
    body["data"].clone()
}

/// The level, detail and advice of a program on a node.
async fn service(h: &Harness, t: &str, node: &str, name: &str) -> (Value, String, String) {
    let all = data(h, t, "GET", "/cluster/services").await;
    let nodes = all.as_array().unwrap();
    let node = nodes.iter().find(|n| n["node_id"] == node).unwrap();
    let services = node["services"].as_array().unwrap();
    let Some(s) = services.iter().find(|s| s["service"] == name) else {
        return (Value::Null, String::new(), String::new());
    };
    let text = |key: &str| s[key].as_str().unwrap_or_default().to_string();
    (s["level"].clone(), text("detail"), text("advice"))
}

/// Status and observation of the checks in Self Test for a node.
async fn self_test(h: &Harness, t: &str, node: &str) -> Vec<(String, String)> {
    let report = data(h, t, "POST", "/tools/self-test").await;
    let groups = report["groups"].as_array().unwrap();
    let group = groups.iter().find(|g| g["category"] == "services").unwrap();
    let text = |r: &Value, key: &str| r[key].as_str().unwrap_or_default().to_string();
    let results = group["results"].as_array().unwrap().iter();
    results
        .filter(|r| r["target_label"] == node)
        .map(|r| (text(r, "status"), text(r, "observed")))
        .collect()
}

fn good() -> MtaState {
    MtaState {
        installed: true,
        running: true,
        policy: PolicyUse::Iris,
        loads: Some("/p/init.lua".into()),
        config_path: "/p/iris_generated.lua".into(),
        config_present: true,
        restart: RestartWay::Ready,
        ..MtaState::default()
    }
}

async fn report(h: &Harness, node: &str, mta: MtaState, rspamd: RspamdState) {
    let repo = iris_db::PgNodeServicesRepository::new(h.db.pool().clone());
    let state = NodeServices { mta, rspamd };
    repo.report(node, &state).await.unwrap();
}

#[tokio::test]
async fn every_node_says_whether_kumomta_works() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(NODES).await;
    report(&h, "n1", good(), RspamdState::default()).await;
    assert_eq!(service(&h, &t, "n1", "kumomta").await.0, "ok");
    assert_eq!(service(&h, &t, "n2", "kumomta").await.0, "unknown");
    let checks = self_test(&h, &t, "n1").await;
    assert!(
        checks.len() == 3 && checks.iter().all(|c| c.0 == "pass"),
        "{checks:?}"
    );
    assert_eq!(self_test(&h, &t, "n2").await[0].0, "unknown");

    let down = || Some("no connection".to_string());
    let cases = [
        (
            MtaState {
                problem: down(),
                ..MtaState::default()
            },
            ("failed", "not installed", "install the package"),
        ),
        (
            MtaState {
                installed: true,
                problem: down(),
                ..MtaState::default()
            },
            ("failed", "not running", "systemctl"),
        ),
        (
            MtaState {
                problem: down(),
                ..good()
            },
            ("failed", "does not answer", "journalctl"),
        ),
        (
            MtaState {
                policy: PolicyUse::Other,
                ..good()
            },
            (
                "failed",
                "does not load /p/iris_generated.lua",
                "iris kumomta install",
            ),
        ),
        (
            MtaState {
                config_present: false,
                ..good()
            },
            ("warning", "no configuration was applied", "apply"),
        ),
        (
            MtaState {
                write_problem: Some("read-only".into()),
                ..good()
            },
            ("failed", "cannot write", "iris kumomta install"),
        ),
        (
            MtaState {
                restart: RestartWay::NeedsRights,
                ..good()
            },
            ("warning", "systemctl", "iris kumomta install"),
        ),
        (
            MtaState {
                stub: true,
                ..MtaState::default()
            },
            ("warning", "stub mode", "iris kumomta install"),
        ),
        (
            // In another container.
            MtaState {
                installed: false,
                running: false,
                loads: None,
                ..good()
            },
            ("ok", "another container", ""),
        ),
    ];
    for (state, (level, detail, advice)) in cases {
        report(&h, "n2", state, RspamdState::default()).await;
        let found = service(&h, &t, "n2", "kumomta").await;
        assert_eq!(found.0, level, "{found:?}");
        assert!(found.1.contains(detail), "{found:?}");
        assert!(found.2.contains(advice), "{found:?}");
    }
}

#[tokio::test]
async fn rspamd_matters_if_inbound_mail_is_to_be_scanned() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let down = RspamdState {
        used: true,
        problem: Some("no connection".into()),
    };
    let up = RspamdState {
        used: true,
        problem: None,
    };
    let level = |state: RspamdState| {
        let (h, t) = (&h, &t);
        async move {
            report(h, "local", good(), state).await;
            service(h, t, "local", "rspamd").await
        }
    };
    assert_eq!(level(RspamdState::default()).await.0, Value::Null);
    assert_eq!(level(down.clone()).await.0, "warning");
    assert_eq!(self_test(&h, &t, "local").await.len(), 4);
    h.exec(SCANNED).await;
    assert_eq!(level(RspamdState::default()).await.0, "warning");
    let failed = level(down).await;
    assert_eq!(failed.0, "failed");
    assert!(failed.1.contains("without a spam check"));
    assert_eq!(level(up).await.0, "ok");
    // Without a cluster there is no proxy.
    assert_eq!(service(&h, &t, "local", "kumo_proxy").await.1, "");
}

#[tokio::test]
async fn the_proxy_is_that_of_the_node_with_the_address() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(NODES).await;
    h.exec(VMTA).await;
    let missing = service(&h, &t, "n1", "kumo_proxy").await;
    assert_eq!(missing.0, "failed");
    assert!(missing.2.contains("iris proxy install"), "{missing:?}");
    let unused = service(&h, &t, "n2", "kumo_proxy").await;
    assert_eq!(unused.0, Value::Null);
    assert!(unused.1.contains("no other node"));

    let (status, _) = h
        .request("GET", "/api/v1/cluster/services", None, None)
        .await;
    assert_eq!(status.as_u16(), 401);
}
