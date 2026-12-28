//! Spec 028: sending limits that all nodes share are one setting of the cluster.

use serde_json::{json, Value};

use crate::support::Harness;

const URI: &str = "/api/v1/global-settings";

fn body(on: Value) -> Value {
    let mut body = json!({
        "bounce_domain": "", "suppression_ttl_secs": 2_592_000,
        "auto_suppress_hard_bounces": true, "soft_bounce_threshold": 5,
        "fbl_require_verification": true
    });
    if !on.is_null() {
        body["cluster_throttles"] = on;
    }
    body
}

async fn put(h: &Harness, t: &str, on: Value) -> Value {
    let (status, reply) = h.request("PUT", URI, Some(t), Some(body(on))).await;
    assert_eq!(status, 200, "{reply}");
    reply
}

async fn in_policy(h: &Harness, t: &str) -> bool {
    let (status, preview) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(t), None)
        .await;
    assert_eq!(status, 200, "{preview}");
    preview.to_string().contains("configure_redis_throttles")
}

#[tokio::test]
async fn turning_it_on_changes_the_policy_of_a_cluster() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    assert!(!in_policy(&h, &t).await);
    let reply = put(&h, &t, json!(true)).await;
    assert_eq!(reply["data"]["cluster_throttles"], true);
    assert_eq!(
        reply["shared_limits"],
        json!({ "clustered": true, "from_file": false })
    );
    assert!(in_policy(&h, &t).await);
    // Clients that do not know the setting leave it as it is.
    let reply = put(&h, &t, Value::Null).await;
    assert_eq!(reply["data"]["cluster_throttles"], true);
}

#[tokio::test]
async fn without_a_cluster_it_has_no_effect_and_says_so() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let reply = put(&h, &t, json!(true)).await;
    assert_eq!(reply["shared_limits"]["clustered"], false);
    assert!(!in_policy(&h, &t).await);
}

#[tokio::test]
async fn starting_a_warm_up_tells_that_the_number_is_divided() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        r#"INSERT INTO cluster_nodes (node_id, status, hostname, spool_paths)
           SELECT n, 'active', n || '.test', '{"data": "/d", "meta": "/m"}'::jsonb
           FROM unnest(ARRAY['n1', 'n2']) n"#,
    )
    .await;
    for (name, ip, shared) in [("a", "192.0.2.1", false), ("b", "192.0.2.2", true)] {
        put(&h, &t, json!(shared)).await;
        let vmta = json!({ "name": name, "ip_address": ip, "ehlo_domain": "a.test",
                           "tls_mode": "opportunistic", "enabled": true });
        let (_, vmta) = h
            .request("POST", "/api/v1/vmtas", Some(&t), Some(vmta))
            .await;
        let plan = json!({ "vmta_id": vmta["data"]["id"], "plan": [50, 100] });
        let (status, w) = h
            .request("POST", "/api/v1/warmup-schedules", Some(&t), Some(plan))
            .await;
        assert_eq!(status, 201, "{w}");
        let id = w["data"]["id"].as_str().unwrap();
        let uri = format!("/api/v1/warmup-schedules/{id}/start");
        let (status, started) = h.request("POST", &uri, Some(&t), None).await;
        assert_eq!(status, 200, "{started}");
        let warned = started["warnings"]
            .to_string()
            .contains("SPLIT_BETWEEN_NODES");
        assert_eq!(warned, !shared, "{started}");
    }
}
