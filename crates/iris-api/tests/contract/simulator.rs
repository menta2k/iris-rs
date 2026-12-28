//! Spec 019: simulating messages and saved tests over the API.

use serde_json::{json, Value};

use crate::support::Harness;

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let path = format!("/api/v1{path}");
    let body = (!body.is_null()).then_some(body);
    let (status, body) = h.request(method, &path, Some(t), body).await;
    (status.as_u16(), body)
}

/// A listener and a rule that sends the class `bulk` through the group `one`.
async fn seed(h: &Harness, t: &str) -> String {
    h.exec(
        "INSERT INTO listeners (name, kind, bind, port, hostname, enabled)
         VALUES ('in', 'submission', '0.0.0.0', 25, 'mx.example.com', true)",
    )
    .await;
    let body = json!({ "name": "a", "ip_address": "192.0.2.1", "ehlo_domain": "a.example.com" });
    let (_, vmta) = call(h, t, "POST", "/vmtas", body).await;
    for group in ["one", "two"] {
        let members = json!([{ "vmta_id": vmta["data"]["id"], "weight": 1 }]);
        let body = json!({ "name": group, "members": members });
        assert_eq!(call(h, t, "POST", "/vmta-groups", body).await.0, 201);
    }
    let body = json!({ "priority": 1, "match_header": "X-Class",
        "match_conditions": { "equals": "bulk" }, "egress_pool": "one" });
    let (status, rule) = call(h, t, "POST", "/routing-rules", body).await;
    assert_eq!(status, 201, "{rule}");
    rule["data"]["id"].as_str().unwrap().to_string()
}

async fn apply(h: &Harness, t: &str) {
    let (status, body) = call(h, t, "POST", "/kumo-config/apply", json!({})).await;
    assert_eq!(status, 200, "{body}");
}

fn message() -> Value {
    json!({ "sender": "a@example.com", "recipient": "b@example.org",
        "headers": [{ "name": "X-Class", "value": "bulk" }] })
}

async fn count(h: &Harness, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(h.db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_change_is_compared_before_it_is_applied() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let rule = seed(&h, &t).await;
    let body = json!({ "message": message(), "targets": ["active", "pending"] });
    let (status, first) = call(&h, &t, "POST", "/simulator/run", body.clone()).await;
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["data"]["results"][0]["result"], Value::Null);
    assert_eq!(first["data"]["results"][1]["result"]["pool"], "one");

    apply(&h, &t).await;
    let path = format!("/routing-rules/{rule}");
    let change = json!({ "priority": 1, "match_header": "X-Class",
        "match_conditions": { "equals": "bulk" }, "egress_pool": "two" });
    let (status, changed) = call(&h, &t, "PATCH", &path, change).await;
    assert_eq!(status, 200, "{changed}");
    let audits = count(&h, "audit_entries").await;
    let (_, got) = call(&h, &t, "POST", "/simulator/run", body).await;
    let results = &got["data"]["results"];
    assert_eq!(results[0]["result"]["pool"], "one", "{got}");
    assert_eq!(results[1]["result"]["pool"], "two");
    assert_ne!(results[0]["revision"], results[1]["revision"]);
    assert_eq!(got["data"]["differences"], json!(["queue", "pool"]));
    assert_eq!(
        count(&h, "audit_entries").await,
        audits,
        "nothing is written"
    );

    let version = json!({ "message": message(), "targets": [1] });
    let (_, got) = call(&h, &t, "POST", "/simulator/run", version).await;
    assert_eq!(got["data"]["results"][0]["result"]["pool"], "one", "{got}");
}

/// Spec 024: a rule may name a VMTA instead of a group.
#[tokio::test]
async fn a_single_vmta_sends() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let path = format!("/routing-rules/{}", seed(&h, &t).await);
    let change = json!({ "priority": 1, "match_header": "X-Class",
        "match_conditions": { "equals": "bulk" }, "egress_pool": "a" });
    assert_eq!(call(&h, &t, "PATCH", &path, change).await.0, 200);
    let body = json!({ "message": message(), "targets": ["pending"] });
    let (_, got) = call(&h, &t, "POST", "/simulator/run", body).await;
    let result = &got["data"]["results"][0]["result"];
    assert_eq!(result["pool"], "a", "{got}");
    assert!(result.to_string().contains("192.0.2.1"), "{result}");
}

#[tokio::test]
async fn unusable_requests_are_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let with = |message: Value, targets: Value| json!({ "message": message, "targets": targets });
    for (body, want) in [
        (
            with(json!({ "recipient": "nobody" }), json!(["pending"])),
            400,
        ),
        (with(message(), json!([])), 400),
        (with(message(), json!(["draft"])), 400),
        (with(message(), json!([1, 1, 1, 1])), 400),
        (with(message(), json!([99])), 404),
        (
            json!({ "message": message(), "targets": ["pending"], "node": "x" }),
            400,
        ),
    ] {
        let (status, answer) = call(&h, &t, "POST", "/simulator/run", body.clone()).await;
        assert_eq!(status, want, "{body}: {answer}");
    }
}

#[tokio::test]
async fn suppressions_are_told_only_to_those_who_may_see_them() {
    let Some(h) = Harness::setup_with(|s| {
        let policy = (*s.policy).clone();
        s.policy =
            std::sync::Arc::new(policy.with_suppression_redis("redis://cache:6379/0", false));
    })
    .await
    else {
        return;
    };
    let t = h.owner_token().await;
    seed(&h, &t).await;
    let body = json!({ "address": "b@example.org", "reason": "manual" });
    assert_eq!(call(&h, &t, "POST", "/suppressions", body).await.0, 201);
    let upper = json!({ "recipient": "B@example.org" });
    let body = json!({ "message": upper, "targets": ["pending"] });
    let (_, got) = call(&h, &t, "POST", "/simulator/run", body.clone()).await;
    let result = &got["data"]["results"][0]["result"];
    assert_eq!(result["decision"], "refused", "{got}");
    assert_eq!(result["text"], "5.7.1 recipient is suppressed");

    let reader = h.token_with("routing:read").await;
    let (status, got) = call(&h, &reader, "POST", "/simulator/run", body).await;
    assert_eq!(status, 200);
    assert_eq!(got["data"]["results"][0]["result"]["decision"], "accepted");
    assert!(got.to_string().contains("was not checked"), "{got}");
}

#[tokio::test]
async fn saved_tests_say_what_a_change_breaks() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let rule = seed(&h, &t).await;
    let test = |name: &str, pool: &str| {
        json!({ "name": name, "message": message(),
            "expected": { "decision": "accepted", "pool": pool } })
    };
    let (status, saved) = call(&h, &t, "POST", "/simulator/tests", test("bulk", "one")).await;
    assert_eq!(status, 201, "{saved}");
    let run = |target: Value| json!({ "target": target });
    let path = "/simulator/tests/run";
    let (_, got) = call(&h, &t, "POST", path, run(json!("active"))).await;
    assert_eq!((&got["data"], &got["revision"]), (&json!([]), &Value::Null));
    let (_, got) = call(&h, &t, "POST", path, run(json!("pending"))).await;
    assert_eq!(got["data"][0]["passed"], true, "{got}");
    let (_, preview) = call(&h, &t, "GET", "/kumo-config/preview", Value::Null).await;
    assert_eq!(got["revision"], preview["revision"]);

    h.exec(&format!(
        "UPDATE routing_rules SET egress_pool = 'two' WHERE id = '{rule}'"
    ))
    .await;
    let (_, got) = call(&h, &t, "POST", path, run(json!("pending"))).await;
    assert_eq!(got["data"][0]["passed"], false);
    assert_eq!(got["data"][0]["actual"]["pool"], "two");

    // Changing them.
    assert_eq!(
        call(&h, &t, "POST", "/simulator/tests", test("bulk", "x"))
            .await
            .0,
        409
    );
    let bad = json!({ "name": "", "message": message(), "expected": { "decision": "accepted" } });
    assert_eq!(call(&h, &t, "POST", "/simulator/tests", bad).await.0, 400);
    let one = format!("/simulator/tests/{}", saved["data"]["id"].as_str().unwrap());
    assert_eq!(call(&h, &t, "PUT", &one, test("bulk", "two")).await.0, 200);
    let (_, got) = call(&h, &t, "POST", path, run(json!("pending"))).await;
    assert_eq!(got["data"][0]["passed"], true);
    assert_eq!(call(&h, &t, "DELETE", &one, Value::Null).await.0, 204);
    assert_eq!(call(&h, &t, "DELETE", &one, Value::Null).await.0, 404);
    assert_eq!(call(&h, &t, "PUT", &one, test("bulk", "two")).await.0, 404);
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_entries WHERE target_type = 'policy_test' ORDER BY action",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "policy_test.create",
            "policy_test.delete",
            "policy_test.update"
        ]
    );
}

#[tokio::test]
async fn at_most_200_tests_and_only_with_permission() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO policy_tests (name, message, expected)
         SELECT 't' || n, '{\"recipient\":\"b@example.org\"}', '{\"decision\":\"refused\"}'
         FROM generate_series(1, 200) n",
    )
    .await;
    let new = json!({ "name": "x", "message": message(), "expected": { "decision": "accepted" } });
    let (status, body) = call(&h, &t, "POST", "/simulator/tests", new.clone()).await;
    assert_eq!(status, 409, "{body}");
    let (_, got) = call(
        &h,
        &t,
        "POST",
        "/simulator/tests/run",
        json!({ "target": "pending" }),
    )
    .await;
    assert_eq!(got["data"].as_array().unwrap().len(), 200);

    let reader = h.token_with("routing:read").await;
    assert_eq!(
        call(&h, &reader, "GET", "/simulator/tests", Value::Null)
            .await
            .0,
        200
    );
    let one = "/simulator/tests/00000000-0000-0000-0000-000000000000";
    for (method, path) in [("POST", "/simulator/tests"), ("PUT", one), ("DELETE", one)] {
        assert_eq!(call(&h, &reader, method, path, new.clone()).await.0, 403);
    }
    let other = h.token_with("mail:read").await;
    let run = json!({ "message": message(), "targets": ["pending"] });
    assert_eq!(call(&h, &other, "POST", "/simulator/run", run).await.0, 403);
    assert_eq!(
        call(&h, &other, "GET", "/simulator/tests", Value::Null)
            .await
            .0,
        403
    );
}

async fn register(h: &Harness, t: &str, node: &str, ip: &str) {
    let body = json!({
        "node_id": node, "listeners": [], "hostname": format!("{node}.example.com"),
        "spool_paths": { "data": "/d", "meta": "/m" }, "owned_egress_ips": [ip],
        "proxy_endpoint": format!("{ip}:5000"), "policy_format_supported": 1
    });
    let (status, body) = call(h, t, "POST", "/cluster/nodes/register", body).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn a_node_has_its_own_policy() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    for (node, ip) in [("iris-1", "192.0.2.11"), ("iris-2", "192.0.2.12")] {
        register(&h, &t, node, ip).await;
    }
    seed(&h, &t).await;
    h.exec("UPDATE vmtas SET owner_node = 'iris-2'").await;
    let run = |node: &str| json!({ "message": message(), "targets": ["pending"], "node": node });
    let mut proxies = vec![];
    for node in ["iris-1", "iris-2"] {
        let (status, got) = call(&h, &t, "POST", "/simulator/run", run(node)).await;
        assert_eq!(status, 200, "{got}");
        proxies.push(got["data"]["results"][0]["result"]["sources"][0]["proxy"].clone());
    }
    assert_eq!(proxies, [json!("192.0.2.12:5000"), Value::Null]);
    let (status, _) = call(&h, &t, "POST", "/simulator/run", run("iris-9")).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn a_node_that_is_behind_is_simulated_with_what_it_uses() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let t = h.owner_token().await;
    for (node, ip) in [("iris-1", "192.0.2.11"), ("iris-2", "192.0.2.12")] {
        register(&h, &t, node, ip).await;
    }
    let rule = seed(&h, &t).await;
    apply(&h, &t).await;
    // Node 2 took this one, and not the next.
    h.exec(
        "UPDATE cluster_nodes SET adopted_epoch = s.epoch, adopted_checksum = s.checksum,
             adopted_snapshot = s.snapshot, adopted_format = s.policy_format
         FROM config_state s WHERE node_id = 'iris-2'",
    )
    .await;
    h.exec(&format!(
        "UPDATE routing_rules SET egress_pool = 'two' WHERE id = '{rule}'"
    ))
    .await;
    apply(&h, &t).await;
    let run = |node: &str| json!({ "message": message(), "targets": ["active"], "node": node });
    for (node, pool) in [("iris-1", "two"), ("iris-2", "one")] {
        let (_, got) = call(&h, &t, "POST", "/simulator/run", run(node)).await;
        assert_eq!(got["data"]["results"][0]["result"]["pool"], pool, "{got}");
    }
}

#[tokio::test]
async fn versions_and_destinations_need_their_own_permission() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    seed(&h, &t).await;
    let route = json!({ "domain": "in.example", "kind": "webhook",
        "destination": "https://hook.example/secret-path" });
    let (status, body) = call(&h, &t, "POST", "/inbound-routes", route).await;
    assert_eq!(status, 201, "{body}");
    apply(&h, &t).await;
    let run =
        |target: Value| json!({ "message": { "recipient": "x@in.example" }, "targets": [target] });
    let (_, got) = call(&h, &t, "POST", "/simulator/run", run(json!("active"))).await;
    assert!(got.to_string().contains("secret-path"), "{got}");

    let reader = h.token_with("routing:read").await;
    let (status, got) = call(&h, &reader, "POST", "/simulator/run", run(json!("active"))).await;
    assert_eq!(status, 200, "{got}");
    assert_eq!(got["data"]["results"][0]["result"]["route"], "webhook");
    assert!(!got.to_string().contains("secret-path"), "{got}");
    assert!(got.to_string().contains("not shown"), "{got}");
    let path = "/simulator/run";
    assert_eq!(call(&h, &reader, "POST", path, run(json!(1))).await.0, 403);
    let tests = json!({ "target": 1 });
    let path = "/simulator/tests/run";
    assert_eq!(call(&h, &reader, "POST", path, tests).await.0, 403);
}
