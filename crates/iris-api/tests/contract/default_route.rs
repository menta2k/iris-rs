//! Spec 027: mail that no routing rule matches.

use serde_json::{json, Value};

use crate::support::Harness;

const URI: &str = "/api/v1/default-route";

/// `node-3` is disabled. The group `all` has `node-1` and `node-3`, `dead` has only `node-3`.
async fn setup() -> Option<(Harness, String)> {
    let h = Harness::setup().await?;
    h.exec(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain, enabled) VALUES
         ('node-1', '192.0.2.1', 'mx1.test', true), ('node-2', '192.0.2.2', 'mx2.test', true),
         ('node-3', '192.0.2.3', 'mx3.test', false)",
    )
    .await;
    h.exec("INSERT INTO vmta_groups (name) VALUES ('all'), ('dead')")
        .await;
    h.exec(
        "INSERT INTO vmta_group_members (group_id, vmta_id)
         SELECT g.id, v.id FROM vmta_groups g, vmtas v
         WHERE v.name = 'node-3' OR (g.name = 'all' AND v.name = 'node-1')",
    )
    .await;
    let token = h.owner_token().await;
    Some((h, token))
}

async fn put(h: &Harness, t: &str, name: Value) -> (u16, Value) {
    let body = json!({ "egress_pool": name });
    let (status, reply) = h.request("PUT", URI, Some(t), Some(body)).await;
    (status.as_u16(), reply)
}

async fn policy(h: &Harness, t: &str) -> String {
    let (status, r) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(t), None)
        .await;
    assert_eq!(status, 200, "{r}");
    r.to_string()
}

async fn id_of(h: &Harness, t: &str, list: &str, name: &str) -> Value {
    let (_, r) = h.request("GET", list, Some(t), None).await;
    let all = r["data"].as_array().unwrap().clone();
    all.into_iter().find(|v| v["name"] == name).unwrap()
}

#[tokio::test]
async fn it_is_set_and_removed() {
    let Some((h, t)) = setup().await else { return };
    let (_, before) = h.request("GET", URI, Some(&t), None).await;
    let none = json!({ "egress_pool": null, "kind": null, "problem": null });
    assert_eq!(before["data"], none);
    for (name, kind) in [("node-1", "vmta"), ("all", "group"), (" node-2 ", "vmta")] {
        let (status, r) = put(&h, &t, json!(name)).await;
        assert_eq!(status, 200, "{r}");
        let want = json!({ "egress_pool": name.trim(), "kind": kind, "problem": null });
        assert_eq!(r["data"], want);
        assert!(policy(&h, &t)
            .await
            .contains(&format!("tenant or '{}'", name.trim())));
    }
    let (_, r) = put(&h, &t, Value::Null).await;
    assert_eq!(r["data"], none);
    assert!(policy(&h, &t).await.contains("tenant or nil"));
}

#[tokio::test]
async fn what_cannot_send_is_refused() {
    let Some((h, t)) = setup().await else { return };
    put(&h, &t, json!("node-1")).await;
    for name in ["node-3", "dead", "gone"] {
        let (status, r) = put(&h, &t, json!(name)).await;
        assert_eq!(status, 400, "{r}");
        assert!(r.to_string().contains(name), "{r}");
    }
    let (status, _) = h.request("PUT", URI, Some(&t), Some(json!({}))).await;
    assert!(status.is_client_error());
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["egress_pool"], "node-1", "unchanged");
    let (status, _) = h.request("GET", URI, None, None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn it_follows_a_rename_and_cannot_be_disabled() {
    let Some((h, t)) = setup().await else { return };
    put(&h, &t, json!("node-1")).await;
    let change = |list: &'static str, mut v: Value, field: &'static str, to: Value| {
        let (h, t) = (&h, &t);
        async move {
            v[field] = to;
            let uri = format!("{list}/{}", v["id"].as_str().unwrap());
            let (status, r) = h.request("PATCH", &uri, Some(t), Some(v)).await;
            (status.as_u16(), r)
        }
    };
    let vmtas = "/api/v1/vmtas";
    let node = id_of(&h, &t, vmtas, "node-1").await;
    let (status, r) = change(vmtas, node.clone(), "enabled", json!(false)).await;
    assert_eq!(status, 409, "{r}");
    let (status, r) = change(vmtas, node, "name", json!("first")).await;
    assert_eq!(status, 200, "{r}");
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["egress_pool"], "first");
    let other = id_of(&h, &t, vmtas, "node-2").await;
    assert_eq!(change(vmtas, other, "enabled", json!(false)).await.0, 200);

    put(&h, &t, json!("all")).await;
    let groups = "/api/v1/vmta-groups";
    let group = id_of(&h, &t, groups, "all").await;
    let dead = id_of(&h, &t, groups, "dead").await["members"].clone();
    for (field, to) in [
        ("enabled", json!(false)),
        ("members", json!([])),
        ("members", dead),
    ] {
        let (status, r) = change(groups, group.clone(), field, to).await;
        assert_eq!(status, 409, "{field}: {r}");
    }
    assert_eq!(change(groups, group, "name", json!("every")).await.0, 200);
    // The only enabled VMTA of the group.
    let first = id_of(&h, &t, vmtas, "first").await;
    let (status, r) = change(vmtas, first.clone(), "enabled", json!(false)).await;
    assert_eq!(status, 409, "{r}");
    // It is broken already, so other changes are possible.
    h.exec("UPDATE vmtas SET enabled = false").await;
    let mut off = first;
    off["enabled"] = json!(false);
    assert_eq!(
        change(vmtas, off, "ip_address", json!("192.0.2.9")).await.0,
        200
    );
}

#[tokio::test]
async fn the_self_test_tells_about_it() {
    let Some((h, t)) = setup().await else { return };
    let status = || async {
        let (_, r) = h
            .request("POST", "/api/v1/tools/self-test", Some(&t), Some(json!({})))
            .await;
        let groups = r["data"]["groups"].as_array().unwrap().clone();
        let mut all = groups
            .iter()
            .flat_map(|g| g["results"].as_array().unwrap().clone());
        all.find(|r| r["check_name"] == "default_route").unwrap()["status"].clone()
    };
    assert_eq!(status().await, "warn");
    put(&h, &t, json!("node-1")).await;
    assert_eq!(status().await, "pass");
    h.exec("UPDATE vmtas SET enabled = false").await;
    assert_eq!(status().await, "fail");
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["problem"], "the VMTA node-1 is disabled");
}
