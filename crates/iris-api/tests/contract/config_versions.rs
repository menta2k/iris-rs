//! Spec 011: reviewed apply, history, comparison and restore over the API.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::support::Harness;

const K: &str = "/api/v1/kumo-config";

struct Client<'a> {
    h: &'a Harness,
    token: String,
}

impl Client<'_> {
    async fn get(&self, path: &str) -> (u16, Value) {
        let path = format!("{K}{path}");
        let (status, body) = self.h.request("GET", &path, Some(&self.token), None).await;
        (status.as_u16(), body)
    }
    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let path = format!("{K}{path}");
        let body = Some(body);
        let (status, body) = self.h.request("POST", &path, Some(&self.token), body).await;
        (status.as_u16(), body)
    }
    async fn vmta(&self, name: &str, ip: &str) {
        let body = json!({ "name": name, "ip_address": ip, "ehlo_domain": "m.example.com" });
        let (status, body) = self
            .h
            .request("POST", "/api/v1/vmtas", Some(&self.token), Some(body))
            .await;
        assert_eq!(status, 201, "{body}");
    }
    async fn revision(&self) -> Value {
        self.get("/preview").await.1["revision"].clone()
    }
    /// Applies what is saved, and returns the version.
    async fn apply(&self, note: &str) -> i64 {
        let body = json!({ "expected_revision": self.revision().await, "note": note });
        let (status, body) = self.post("/apply", body).await;
        assert_eq!(status, 200, "{body}");
        body["version"].as_i64().unwrap()
    }
    async fn plan(&self, version: i64) -> Value {
        let (status, body) = self.get(&format!("/versions/{version}/restore-plan")).await;
        assert_eq!(status, 200, "{body}");
        body["data"].clone()
    }
}

async fn owner(h: &Harness) -> Client<'_> {
    let token = h.owner_token().await;
    Client { h, token }
}

/// A user who only has `permissions`.
async fn user<'a>(h: &'a Harness, name: &str, permissions: &[&str]) -> Client<'a> {
    h.exec(&format!("INSERT INTO roles (name) VALUES ('{name}')"))
        .await;
    for p in permissions {
        h.exec(&format!(
            "INSERT INTO role_permissions (role_id, permission)
             SELECT id, '{p}' FROM roles WHERE name = '{name}'"
        ))
        .await;
    }
    let token = h.token_for_role(name).await;
    Client { h, token }
}

#[tokio::test]
async fn an_unseen_change_is_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let c = owner(&h).await;
    c.vmta("a", "10.0.0.1").await;
    let reviewed = c.revision().await;
    c.vmta("b", "10.0.0.2").await;

    let (status, body) = c
        .post("/apply", json!({ "expected_revision": reviewed }))
        .await;
    assert_eq!(status, 409);
    assert_eq!(body["error"]["code"], "REVISION_CHANGED");
    let current = c.revision().await;
    assert_eq!(body["error"]["details"]["current_revision"], current);
    let (_, applied) = c.get("/applied").await;
    assert_eq!(applied["data"]["content"], "", "nothing was applied");

    let (_, audit) = h
        .request("GET", "/api/v1/audit", Some(&c.token), None)
        .await;
    let refused = |e: &&Value| e["action"] == "kumo_config.apply" && e["success"] == false;
    assert_eq!(
        audit["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter(refused)
            .count(),
        1
    );

    let (status, body) = c
        .post("/apply", json!({ "expected_revision": current }))
        .await;
    assert_eq!(
        (status, &body["version_created"]),
        (200, &json!(true)),
        "{body}"
    );
    // A script without a body works as before.
    let (status, body) = h
        .request("POST", &format!("{K}/apply"), Some(&c.token), None)
        .await;
    assert_eq!(
        (status.as_u16(), &body["version_created"]),
        (200, &json!(false))
    );
}

#[tokio::test]
async fn unusable_requests_are_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let c = owner(&h).await;
    for body in [
        json!({ "note": "x".repeat(501) }),
        json!({ "expected_revison": "typo" }),
        json!([]),
    ] {
        assert_eq!(c.post("/apply", body.clone()).await.0, 400, "{body}");
    }
    for (path, status) in [
        ("/diff?from=1&to=x", 400),
        ("/diff?from=1", 400),
        ("/diff?from=1&to=pending", 404),
        ("/versions/9", 404),
        ("/versions/9/restore-plan", 404),
    ] {
        assert_eq!(c.get(path).await.0, status, "{path}");
    }
}

/// SC-001: two administrators apply at the same time what each of them saw.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_applies_never_include_an_unseen_change() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let c = owner(&h).await;
    for round in 0..8 {
        c.vmta(&format!("a{round}"), &format!("10.0.1.{round}"))
            .await;
        let preview = c.get("/preview").await.1;
        let body = json!({ "expected_revision": preview["revision"] });
        let ip = format!("10.0.2.{round}");
        let (one, two, ()) = tokio::join!(
            c.post("/apply", body.clone()),
            c.post("/apply", body.clone()),
            c.vmta("concurrent", &ip),
        );
        let applied = [&one, &two].iter().filter(|r| r.0 == 200).count();
        assert!([&one, &two].iter().all(|r| r.0 == 200 || r.0 == 409));
        if applied > 0 {
            // Also not if the other change was saved in the meantime.
            let (_, now) = c.get("/applied").await;
            assert_eq!(now["data"]["content"], preview["content"], "round {round}");
        }
        h.exec("DELETE FROM vmtas WHERE name = 'concurrent'").await;
    }
}

#[tokio::test]
async fn versions_and_differences() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let c = owner(&h).await;
    c.vmta("a", "10.0.0.1").await;
    let first = c.apply("first").await;
    c.vmta("b", "10.0.0.2").await;
    let (_, preview) = c.get("/preview").await;
    assert_eq!(preview["active_version"], first);
    assert_eq!(preview["changes"][0]["name"], "b");
    assert!(preview.get("nodes").is_none(), "there is no cluster");
    let second = c.apply("second").await;
    assert_eq!(c.get("/preview").await.1["changes"], json!([]));

    let (_, list) = c.get("/versions?page_size=1").await;
    assert_eq!(list["meta"]["total"], 2);
    let latest = &list["data"][0];
    assert_eq!(
        (&latest["version"], &latest["note"]),
        (&json!(second), &json!("second"))
    );
    assert_eq!(latest["author"], "owner@example.com");
    assert_eq!(latest["summary"], json!({ "vmta": { "added": 1 } }));
    assert_eq!(
        (&latest["active"], &latest["restored_from"]),
        (&json!(true), &Value::Null)
    );

    let (_, one) = c.get(&format!("/versions/{first}")).await;
    assert!(one["data"]["content"]
        .as_str()
        .unwrap()
        .contains("10.0.0.1"));
    assert_eq!(one["data"]["active"], false);
    assert!(one["data"].get("snapshot").is_none(), "it is not shown raw");

    let (_, d) = c.get(&format!("/diff?from={first}&to={second}")).await;
    let change = &d["data"]["changes"][0];
    assert_eq!(
        (&change["entity"], &change["change"]),
        (&json!("vmta"), &json!("added"))
    );
    assert!(d["data"]["policy_diff"].as_str().unwrap().contains("+"));
    h.exec("UPDATE vmtas SET ip_address = '10.0.0.9' WHERE name = 'b'")
        .await;
    let (_, d) = c.get(&format!("/diff?from={second}&to=pending")).await;
    assert_eq!(d["data"]["changes"][0]["fields"][0]["new"], "10.0.0.9");
}

#[tokio::test]
async fn restore_and_apply() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let c = owner(&h).await;
    c.vmta("a", "10.0.0.1").await;
    let first = c.apply("good").await;
    h.exec("UPDATE vmtas SET ip_address = '10.9.9.9'").await;
    c.vmta("new", "10.0.0.2").await;
    c.apply("bad").await;

    let plan = c.plan(first).await;
    assert_eq!(plan["changes"].as_array().unwrap().len(), 1);
    assert_eq!(plan["disabled"][0]["name"], "new");
    let restore = format!("/versions/{first}/restore");
    let (status, body) = c.post(&restore, json!({ "base_revision": "old" })).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("REVISION_CHANGED"))
    );
    let body = json!({ "base_revision": plan["base_revision"] });
    let (status, body) = c.post(&restore, body).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["disabled"], 1);
    assert_eq!(body["data"]["revision"], c.revision().await);

    let (_, applied) = c.get("/applied").await;
    assert!(
        applied["data"]["content"]
            .as_str()
            .unwrap()
            .contains("10.9.9.9"),
        "not applied yet"
    );
    let third = c.apply("").await;
    let (_, v) = c.get(&format!("/versions/{third}")).await;
    assert_eq!(
        (&v["data"]["restored_from"], &v["data"]["note"]),
        (&json!(first), &Value::Null)
    );
    let (_, original) = c.get(&format!("/versions/{first}")).await;
    assert_eq!(v["data"]["content"], original["data"]["content"]);
}

#[tokio::test]
async fn a_restore_needs_the_permissions_for_what_it_changes() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let c = owner(&h).await;
    c.vmta("a", "10.0.0.1").await;
    let first = c.apply("").await;
    let restore = format!("/versions/{first}/restore");

    let reader = user(&h, "reader", &["vmta:read"]).await;
    let nobody = user(&h, "nobody", &["mail:read"]).await;
    let editor = user(&h, "editor", &["vmta:read", "vmta:write"]).await;
    for path in [
        "/versions",
        "/diff?from=1&to=pending",
        "/versions/1",
        "/versions/1/restore-plan",
    ] {
        assert_eq!(reader.get(path).await.0, 200, "{path}");
        assert_eq!(nobody.get(path).await.0, 403, "{path}");
    }
    let base = |plan: Value| json!({ "base_revision": plan["base_revision"] });
    assert_eq!(
        reader.post(&restore, base(c.plan(first).await)).await.0,
        403
    );

    let route = "INSERT INTO inbound_routes (domain, type, destination) VALUES ('x.example', 'maildir', '/m')";
    let rule = "INSERT INTO routing_rules (priority, match_type, mailclass, egress_pool)
        VALUES (1, 'mailclass', 'bulk', 'a')";
    let tls = "INSERT INTO tls_policies (domain, mode) VALUES ('x.example', 'relax')";
    let dkim = "INSERT INTO dkim_domains (domain, selector, public_key, private_key)
        VALUES ('x.example', 's', 'p', 'e')";
    for (add, remove) in [
        (route, "DELETE FROM inbound_routes"),
        (rule, "DELETE FROM routing_rules"),
        (tls, "DELETE FROM tls_policies"),
        (dkim, "DELETE FROM dkim_domains"),
    ] {
        h.exec(add).await;
        let (status, body) = editor.post(&restore, base(c.plan(first).await)).await;
        assert_eq!(status, 403, "{add}: {body}");
        h.exec(remove).await;
    }
    h.exec("UPDATE vmtas SET ip_address = '10.0.0.7'").await;
    let (status, body) = editor.post(&restore, base(c.plan(first).await)).await;
    assert_eq!(status, 200, "{body}");
}

struct Follower;
impl iris_cluster::Leadership for Follower {
    fn state(&self) -> iris_cluster::LeadershipState {
        iris_cluster::LeadershipState {
            node_id: iris_cluster::NodeId::new("n2"),
            role: iris_cluster::Role::Follower,
            term: iris_cluster::Term::new(5),
            leader_id: Some(iris_cluster::NodeId::new("n1")),
            has_quorum: true,
        }
    }
}

#[tokio::test]
async fn only_the_leader_restores() {
    let Some(h) = Harness::setup_with_leadership(Arc::new(Follower)).await else {
        return;
    };
    let c = owner(&h).await;
    let (status, body) = c
        .post("/versions/1/restore", json!({ "base_revision": "x" }))
        .await;
    assert_eq!(status, 409, "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("n1"));
    assert_eq!(c.post("/apply", json!({})).await.0, 409);
    let (_, audit) = h
        .request("GET", "/api/v1/audit", Some(&c.token), None)
        .await;
    let refused = |action: &str| {
        let entries = audit["data"].as_array().unwrap().iter();
        entries
            .filter(|e| e["action"] == action && e["success"] == false)
            .count()
    };
    assert_eq!(
        (refused("kumo_config.restore"), refused("kumo_config.apply")),
        (1, 1)
    );
}

#[tokio::test]
async fn a_cluster_shows_which_nodes_change_and_have_changed() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let c = owner(&h).await;
    for n in ["n1", "n2"] {
        h.exec(&format!(
            "INSERT INTO cluster_nodes (node_id, status, hostname, spool_paths) VALUES ('{n}', 'active',
                '{n}.example.com', jsonb_build_object('data', '/d', 'meta', '/m'))"
        ))
        .await;
    }
    let first = c.apply("").await;
    h.exec(
        "INSERT INTO listeners (name, kind, port, hostname, node_id)
         VALUES ('sub', 'submission', 587, 'm.example.com', 'n2')",
    )
    .await;
    let (_, p) = c.get("/preview").await;
    let node = |id: &str, changed: bool| json!({ "node_id": id, "changed": changed, "restart_required": changed });
    assert_eq!(p["nodes"], json!([node("n1", false), node("n2", true)]));

    let second = c.apply("").await;
    h.exec(
        "UPDATE cluster_nodes n SET adopted_epoch = s.epoch, adopted_checksum = s.checksum
         FROM config_state s WHERE node_id = 'n1'",
    )
    .await;
    let (_, v) = c.get(&format!("/versions/{second}")).await;
    let adopted =
        json!([{ "node_id": "n1", "adopted": true }, { "node_id": "n2", "adopted": false }]);
    assert_eq!(v["data"]["nodes"], adopted);
    let (_, old) = c.get(&format!("/versions/{first}")).await;
    assert!(old["data"].get("nodes").is_none());
}

/// SC-005: whatever contains a password is masked in versions and comparisons.
#[tokio::test]
async fn no_secret_is_in_a_version_or_a_comparison() {
    let Some(h) = Harness::setup_with(|s| {
        let policy = (*s.policy).clone();
        let url = "redis://user:LEAK-redis@127.0.0.1:6379/0";
        s.policy = Arc::new(policy.with_suppression_redis(url, false));
    })
    .await
    else {
        return;
    };
    let c = owner(&h).await;
    let post = |path: &'static str, body: Value| {
        let (h, token) = (&h, &c.token);
        async move {
            let path = format!("/api/v1/{path}");
            let (status, body) = h.request("POST", &path, Some(token), Some(body)).await;
            assert!(status.is_success(), "{path}: {body}");
        }
    };
    post(
        "dkim-domains",
        json!({ "domain": "example.com", "selector": "s" }),
    )
    .await;
    post(
        "injection-credentials",
        json!({ "name": "u", "username": "u", "password": "LEAK-smtp" }),
    )
    .await;
    post("inbound-routes", json!({ "domain": "in.example.com", "kind": "webhook", "webhook_sign": true,
        "webhook_secret": "LEAK-signing", "destination": "https://u:LEAK'LEAK-basic@hook.example/x?key=LEAK-key" }))
    .await;
    post(
        "listeners",
        json!({ "name": "sub", "kind": "submission", "port": 587,
        "hostname": "m.example.com", "require_auth": true }),
    )
    .await;
    let first = c.apply("").await;
    c.vmta("a", "10.0.0.1").await;
    h.exec("UPDATE inbound_routes SET destination = 'https://u:LEAK-2@hook.example/x?key=LEAK-2'")
        .await;
    let second = c.apply("").await;
    h.exec(
        "UPDATE inbound_routes SET destination = '/mail', type = 'maildir', webhook_sign = false",
    )
    .await;

    let mut seen = String::new();
    for path in [
        format!("/versions/{first}"),
        format!("/diff?from={first}&to={second}"),
        format!("/diff?from={second}&to=pending"),
        format!("/versions/{second}/restore-plan"),
        "/versions".into(),
    ] {
        let (status, body) = c.get(&path).await;
        assert_eq!(status, 200, "{path}");
        seen.push_str(&body.to_string());
    }
    seen.push_str(&c.get("/preview").await.1["changes"].to_string());
    let stored: String = sqlx::query_scalar(
        "SELECT string_agg(concat(content, snapshot, summary, note), '') FROM config_versions",
    )
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    let encrypted: Vec<String> = sqlx::query_scalar(
        "SELECT private_key FROM dkim_domains UNION ALL SELECT password FROM injection_credentials
         UNION ALL SELECT webhook_secret FROM inbound_routes",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    assert!(stored.contains("redis://***@127.0.0.1") && seen.contains("hook.example"));
    for (place, text) in [("the API", &seen), ("a stored version", &stored)] {
        for word in encrypted
            .iter()
            .map(String::as_str)
            .chain(["LEAK", "PRIVATE KEY"])
        {
            assert!(
                !word.is_empty() && !text.contains(word),
                "{word} in {place}"
            );
        }
    }
}

#[test]
fn the_endpoints_are_documented() {
    let doc =
        serde_json::to_value(<iris_api::routes::ApiDoc as utoipa::OpenApi>::openapi()).unwrap();
    for path in [
        "preview",
        "apply",
        "versions",
        "diff",
        "versions/{version}",
        "versions/{version}/restore-plan",
        "versions/{version}/restore",
    ] {
        assert!(doc["paths"].get(format!("{K}/{path}")).is_some(), "{path}");
    }
}
