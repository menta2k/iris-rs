//! Spec 016: warm-ups and sending addresses.

use serde_json::{json, Value};

use crate::support::Harness;

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = (!body.is_null()).then_some(body);
    let (status, body) = h
        .request(method, &format!("/api/v1{path}"), Some(t), body)
        .await;
    (status.as_u16(), body)
}

async fn vmta(h: &Harness, name: &str, ip: &str) -> String {
    let id: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ($1, $2, $1 || '.example.com')
         RETURNING id",
    )
    .bind(name)
    .bind(ip)
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    id.to_string()
}

fn codes(body: &Value) -> Vec<&str> {
    let warnings = body["warnings"].as_array().unwrap();
    warnings.iter().filter_map(|w| w["code"].as_str()).collect()
}

#[tokio::test]
async fn a_warm_up_from_draft_to_deletion() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let new = vmta(&h, "new", "192.0.2.1").await;
    let body = json!({ "vmta_id": new, "plan": [50, 100, 200], "auto_resume": true });
    let (status, created) = call(&h, &t, "POST", "/warmup-schedules", body.clone()).await;
    assert_eq!(status, 201, "{created}");
    let w = &created["data"];
    assert_eq!(w["status"], "draft");
    assert_eq!(
        (&w["vmta_name"], &w["ip"]),
        (&json!("new"), &json!("192.0.2.1"))
    );
    assert_eq!(
        (&w["daily_limit"], &w["applied"]),
        (&json!(50), &json!(false))
    );
    assert_eq!(w["max_bounce_rate"], 0.05);
    let path = format!("/warmup-schedules/{}", w["id"].as_str().unwrap());
    let (status, _) = call(&h, &t, "POST", "/warmup-schedules", body).await;
    assert_eq!(status, 409, "one at a time");

    let go = |what: &str| format!("{path}/{what}");
    assert_eq!(call(&h, &t, "POST", &go("pause"), Value::Null).await.0, 409);
    let (status, started) = call(&h, &t, "POST", &go("start"), Value::Null).await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(codes(&started), ["NEEDS_APPLY"]);
    assert_eq!(call(&h, &t, "POST", &go("start"), Value::Null).await.0, 409);

    // It is part of the configuration now, but a new day is not.
    let revision = || async {
        let (_, p) = call(&h, &t, "GET", "/kumo-config/preview", Value::Null).await;
        (p["revision"].clone(), p["content"].clone())
    };
    let before = revision().await;
    let policy = before.1.as_str().unwrap();
    assert!(policy.contains("iris_warmup_rates("), "{policy}");
    h.exec("UPDATE warmup_schedules SET stage = 1, stage_since = now()")
        .await;
    assert_eq!(before, revision().await);

    let (_, paused) = call(&h, &t, "POST", &go("pause"), Value::Null).await;
    assert_eq!(paused["data"]["status"], "paused");
    assert_eq!(paused["data"]["paused_by_iris"], false);
    let (_, resumed) = call(&h, &t, "POST", &go("resume"), Value::Null).await;
    assert_eq!(
        (&resumed["data"]["status"], &resumed["data"]["stage"]),
        (&json!("active"), &json!(1))
    );

    let (status, body) = call(&h, &t, "PATCH", &path, json!({ "plan": [60] })).await;
    assert_eq!(status, 400, "today must stay in the plan: {body}");
    let (status, body) = call(&h, &t, "PATCH", &path, json!({ "plan": [60, 120] })).await;
    assert_eq!((status, &body["data"]["daily_limit"]), (200, &json!(120)));
    assert_eq!(body["data"]["auto_resume"], true, "what is missing stays");

    let (_, stats) = call(&h, &t, "GET", "/warmup/stats", Value::Null).await;
    assert_eq!(
        (
            &stats["data"][0]["daily_limit"],
            &stats["data"][0]["sent_today"]
        ),
        (&json!(120), &json!(0))
    );

    let (_, events) = call(&h, &t, "GET", &go("events"), Value::Null).await;
    let kinds: Vec<_> = events["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["changed", "resumed", "paused", "started", "created"]
    );
    assert_eq!(events["data"][0]["detail"], "Changed: plan.");

    assert_eq!(call(&h, &t, "DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(call(&h, &t, "GET", &go("events"), Value::Null).await.0, 404);
    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_entries WHERE action LIKE 'warmup.%'")
            .fetch_one(h.db.pool())
            .await
            .unwrap();
    assert_eq!(audited, 6);
}

#[tokio::test]
async fn unusable_input_is_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let new = vmta(&h, "new", "192.0.2.1").await;
    for (body, about) in [
        (json!({ "plan": [50] }), "vmta_id"),
        (json!({ "vmta_id": new }), "1 to 90 days"),
        (
            json!({ "vmta_id": new, "plan": [50, 40] }),
            "fewer messages",
        ),
        (json!({ "vmta_id": new, "plan": [0] }), "messages"),
        (
            json!({ "vmta_id": new, "plan": [50], "max_bounce_rate": 0 }),
            "max_bounce_rate",
        ),
        (
            json!({ "vmta_id": uuid::Uuid::nil(), "plan": [50] }),
            "VMTA",
        ),
    ] {
        let (status, answer) = call(&h, &t, "POST", "/warmup-schedules", body.clone()).await;
        assert_eq!(status, 400, "{body}");
        assert!(answer.to_string().contains(about), "{answer}");
    }
    let (status, plan) = call(
        &h,
        &t,
        "POST",
        "/warmup-schedules/plan",
        json!({ "target": 50_000, "days": 4 }),
    )
    .await;
    assert_eq!(
        (status, &plan["data"]["plan"]),
        (200, &json!([50, 500, 5_000, 50_000]))
    );
    let (status, _) = call(
        &h,
        &t,
        "POST",
        "/warmup-schedules/plan",
        json!({ "target": 1, "days": 91 }),
    )
    .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn starting_warns_and_needs_a_plan() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let new = vmta(&h, "new", "192.0.2.1").await;
    let old = vmta(&h, "old", "192.0.2.2").await;
    h.exec("INSERT INTO vmta_groups (name) VALUES ('pool')")
        .await;
    h.exec("INSERT INTO vmta_group_members (group_id, vmta_id) SELECT g.id, v.id FROM vmta_groups g, vmtas v").await;
    h.exec("INSERT INTO ip_health (ip, listed_on, checked_at) VALUES ('192.0.2.2',
            '[{\"zone\": \"zen.example\", \"since\": \"2026-01-01T00:00:00Z\", \"detail\": \"\"}]', now())").await;

    // As an earlier version left it.
    let id: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO warmup_schedules (vmta_id, curve) SELECT id, '{\"day1\": 50}' FROM vmtas
         WHERE name = 'new' RETURNING id",
    )
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    let start = format!("/warmup-schedules/{id}/start");
    assert_eq!(call(&h, &t, "POST", &start, Value::Null).await.0, 400);
    let path = format!("/warmup-schedules/{id}");
    assert_eq!(
        call(&h, &t, "PATCH", &path, json!({ "plan": [50] }))
            .await
            .0,
        200
    );
    let (_, body) = call(&h, &t, "POST", &start, Value::Null).await;
    assert_eq!(
        codes(&body),
        ["NEEDS_APPLY"],
        "the group has another source"
    );

    let body = json!({ "vmta_id": old, "plan": [50] });
    let (_, second) = call(&h, &t, "POST", "/warmup-schedules", body).await;
    let start = format!(
        "/warmup-schedules/{}/start",
        second["data"]["id"].as_str().unwrap()
    );
    h.exec("UPDATE vmtas SET enabled = false WHERE name = 'old'")
        .await;
    assert_eq!(
        call(&h, &t, "POST", &start, Value::Null).await.0,
        400,
        "its VMTA is off"
    );
    h.exec("UPDATE vmtas SET enabled = true").await;
    h.exec("INSERT INTO routing_rules (match_type, match_recipient, egress_pool) VALUES ('recipient_domain', 'x.test', 'old')")
        .await;
    let (_, body) = call(&h, &t, "POST", &start, Value::Null).await;
    assert_eq!(
        codes(&body),
        [
            "ONLY_SOURCE_IN_GROUP",
            "ONLY_SOURCE_IN_RULE",
            "LISTED",
            "NEEDS_APPLY"
        ]
    );
    let other = json!({ "vmta_id": new });
    let path = format!(
        "/warmup-schedules/{}",
        second["data"]["id"].as_str().unwrap()
    );
    assert_eq!(call(&h, &t, "PATCH", &path, other).await.0, 400);
}

#[tokio::test]
async fn a_draft_can_only_move_to_a_free_vmta() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (taken, own) = (
        vmta(&h, "taken", "192.0.2.1").await,
        vmta(&h, "own", "192.0.2.2").await,
    );
    let mut path = String::new();
    for v in [&taken, &own] {
        let body = json!({ "vmta_id": v, "plan": [50] });
        let (_, w) = call(&h, &t, "POST", "/warmup-schedules", body).await;
        path = format!("/warmup-schedules/{}", w["data"]["id"].as_str().unwrap());
    }
    let nobody = uuid::Uuid::nil().to_string();
    for (v, status) in [(taken, 409), (nobody, 400), (own, 200)] {
        let body = json!({ "vmta_id": v });
        assert_eq!(call(&h, &t, "PATCH", &path, body).await.0, status);
    }
}

#[tokio::test]
async fn it_says_why_it_waits_and_can_be_kept_paused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let body = json!({ "vmta_id": vmta(&h, "new", "192.0.2.1").await, "plan": [50] });
    let (_, w) = call(&h, &t, "POST", "/warmup-schedules", body).await;
    let path = format!("/warmup-schedules/{}", w["data"]["id"].as_str().unwrap());
    assert_eq!(w["data"]["waits_for"], Value::Null);
    let start = format!("{path}/start");
    let (_, w) = call(&h, &t, "POST", &start, Value::Null).await;
    assert_eq!(w["data"]["waits_for"], "apply");
    h.exec("UPDATE vmtas SET enabled = false").await;
    let (_, list) = call(&h, &t, "GET", "/warmup-schedules", Value::Null).await;
    assert_eq!(list["data"][0]["waits_for"], "vmta");

    h.exec("UPDATE warmup_schedules SET status = 'paused', paused_by_iris = true")
        .await;
    let pause = format!("{path}/pause");
    let (status, body) = call(&h, &t, "POST", &pause, Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["paused_by_iris"], false);
    assert_eq!(call(&h, &t, "POST", &pause, Value::Null).await.0, 409);
}

#[tokio::test]
async fn sending_addresses_have_a_state_with_reasons() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let good = vmta(&h, "good", "8.8.4.4").await;
    vmta(&h, "quiet", "192.0.2.2").await;
    for (source, kind, count) in [("good", "delivered", 990), ("good", "bounced", 10)] {
        h.exec(&format!(
            "INSERT INTO mail_stats_hourly (hour, provider, egress_source, domain, kind, count)
             VALUES (date_trunc('hour', now(), 'UTC'), 'google', '{source}', 'gmail.com', '{kind}', {count})"
        ))
        .await;
    }
    let (status, body) = call(&h, &t, "GET", "/sending-ips", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let ips = body["data"].as_array().unwrap();
    assert_eq!(
        (&ips[0]["name"], &ips[0]["state"]),
        (&json!("good"), &json!("good"))
    );
    assert_eq!(ips[0]["day"]["bounce_rate"], 0.01);
    assert_eq!(
        (&ips[1]["state"], &ips[1]["listed_on"]),
        (&json!("unknown"), &Value::Null)
    );

    let path = format!("/sending-ips/{good}");
    let (status, one) = call(&h, &t, "GET", &format!("{path}?period=24h"), Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(one["data"]["providers"][0]["name"], "Google");
    assert_eq!(one["data"]["events"], json!([]));
    assert_eq!(
        call(&h, &t, "GET", &format!("{path}?period=1y"), Value::Null)
            .await
            .0,
        400
    );

    let (status, checked) = call(&h, &t, "POST", &format!("{path}/check"), Value::Null).await;
    assert_eq!(status, 200, "{checked}");
    assert_eq!(checked["data"]["state"], "watch", "it has no name");
    assert_eq!(checked["data"]["reverse_dns"]["status"], "wrong");
    // No list is configured, so nobody can say that it is on none.
    assert_eq!(checked["data"]["lists_asked"], false);
    assert_eq!(checked["data"]["listed_on"], Value::Null);
    h.dns.set_reverse("8.8.4.4", "good.example.com", "8.8.4.4");
    let (_, checked) = call(&h, &t, "POST", &format!("{path}/check"), Value::Null).await;
    assert_eq!(checked["data"]["state"], "good");
    let missing = format!("/sending-ips/{}", uuid::Uuid::nil());
    assert_eq!(call(&h, &t, "GET", &missing, Value::Null).await.0, 404);
}

#[tokio::test]
async fn reading_and_writing_need_permissions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let (reader, nobody) = (
        h.token_with("vmta:read").await,
        h.token_with("mail:read").await,
    );
    let id = uuid::Uuid::nil();
    for path in [
        "/warmup-schedules".into(),
        "/warmup/stats".into(),
        "/sending-ips".into(),
        format!("/sending-ips/{id}"),
        format!("/warmup-schedules/{id}/events"),
    ] {
        assert_eq!(
            call(&h, &nobody, "GET", &path, Value::Null).await.0,
            403,
            "{path}"
        );
        assert_ne!(
            call(&h, &reader, "GET", &path, Value::Null).await.0,
            403,
            "{path}"
        );
    }
    for (method, path, body) in [
        ("POST", "/warmup-schedules".into(), json!({})),
        ("PATCH", format!("/warmup-schedules/{id}"), json!({})),
        ("DELETE", format!("/warmup-schedules/{id}"), Value::Null),
        ("POST", format!("/warmup-schedules/{id}/start"), Value::Null),
        ("POST", format!("/warmup-schedules/{id}/pause"), Value::Null),
        (
            "POST",
            format!("/warmup-schedules/{id}/resume"),
            Value::Null,
        ),
        ("POST", format!("/sending-ips/{id}/check"), Value::Null),
    ] {
        assert_eq!(
            call(&h, &reader, method, &path, body).await.0,
            403,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn shared_address_sources_preserve_identity_and_access() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let reader = h.token_with("vmta:read").await;
    let outsider = h.token_with("mail:read").await;
    let first = vmta(&h, "first", "192.0.2.47").await;
    let second = vmta(&h, "second", "192.0.2.47").await;
    let disabled = vmta(&h, "disabled", "192.0.2.48").await;
    h.exec("UPDATE vmtas SET enabled = false WHERE name = 'disabled'")
        .await;
    h.exec("INSERT INTO warmup_schedules (ip) VALUES ('192.0.2.47')")
        .await;
    for (name, member) in [("primary", &first), ("secondary", &second)] {
        let (status, reply) = call(
            &h,
            &owner,
            "POST",
            "/vmta-groups",
            json!({"name": name, "members": [{"vmta_id": member}]}),
        )
        .await;
        assert_eq!(status, 201, "{reply}");
    }
    assert_eq!(
        call(
            &h,
            &owner,
            "PUT",
            "/default-route",
            json!({"egress_pool": "primary"})
        )
        .await
        .0,
        200
    );
    for (id, name, enabled) in [
        (&first, "first", true),
        (&second, "second", true),
        (&disabled, "disabled", false),
    ] {
        let path = format!("/sending-ips/{id}");
        let (status, reply) = call(&h, &reader, "GET", &path, Value::Null).await;
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["data"]["vmta_id"], *id);
        assert_eq!(reply["data"]["name"], name);
        assert_eq!(reply["data"]["enabled"], enabled);
        assert!(reply["data"]["warmup"].is_null());
        assert_eq!(call(&h, &outsider, "GET", &path, Value::Null).await.0, 403);
    }
    let (_, groups) = call(&h, &reader, "GET", "/vmta-groups", Value::Null).await;
    assert_eq!(groups["data"][0]["members"][0]["vmta_id"], first);
    assert_eq!(groups["data"][1]["members"][0]["vmta_id"], second);
    for path in ["/default-route", "/routing-rules"] {
        assert_eq!(call(&h, &reader, "GET", path, Value::Null).await.0, 403);
        assert_eq!(call(&h, &owner, "GET", path, Value::Null).await.0, 200);
    }
    let (_, warmups) = call(&h, &reader, "GET", "/warmup-schedules", Value::Null).await;
    assert!(warmups["data"][0]["vmta_id"].is_null());
    assert_eq!(warmups["data"][0]["ip"], "192.0.2.47");
}

#[tokio::test]
async fn stale_warmup_mutations_are_rejected_after_reassignment() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let reader = h.token_with("vmta:read").await;
    let first = vmta(&h, "first", "192.0.2.47").await;
    let second = vmta(&h, "second", "192.0.2.47").await;
    let (status, reply) = call(
        &h,
        &owner,
        "POST",
        "/warmup-schedules",
        json!({"vmta_id": first, "plan": [50, 100]}),
    )
    .await;
    assert_eq!(status, 201, "{reply}");
    let id = reply["data"]["id"].as_str().unwrap();
    let path = format!("/warmup-schedules/{id}");
    let revision = reply["data"]["updated_at"]
        .as_str()
        .unwrap_or("2027-01-01T01:00:00Z");
    let stale = format!("?expected_vmta_id={first}&expected_updated_at={revision}");
    let (status, changed) = call(&h, &owner, "PATCH", &path, json!({"vmta_id": second})).await;
    assert_eq!(status, 200, "{changed}");
    for (method, suffix, body) in [
        ("POST", "/start", Value::Null),
        ("PATCH", "", json!({"plan": [100, 200]})),
        ("DELETE", "", Value::Null),
    ] {
        let target = format!("{path}{suffix}{stale}");
        assert_eq!(
            call(&h, &reader, method, &target, body.clone()).await.0,
            403
        );
        let (status, reply) = call(&h, &owner, method, &target, body).await;
        assert_eq!(status, 409, "{method} {target}: {reply}");
    }
    let fresh = changed["data"]["updated_at"].as_str().unwrap();
    let expected =
        |revision: &str| format!("?expected_vmta_id={second}&expected_updated_at={revision}");
    let (status, started) = call(
        &h,
        &owner,
        "POST",
        &format!("{path}/start{}", expected(fresh)),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["data"]["vmta_id"], second);
    let revision = started["data"]["updated_at"].as_str().unwrap();
    let (status, paused) = call(
        &h,
        &owner,
        "POST",
        &format!("{path}/pause{}", expected(revision)),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{paused}");
    let (status, _) = call(
        &h,
        &owner,
        "POST",
        &format!("{path}/resume{}", expected(revision)),
        Value::Null,
    )
    .await;
    assert_eq!(status, 409);
    let revision = paused["data"]["updated_at"].as_str().unwrap();
    let (status, resumed) = call(
        &h,
        &owner,
        "POST",
        &format!("{path}/resume{}", expected(revision)),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{resumed}");
    let (_, history) = call(&h, &reader, "GET", &format!("{path}/events"), Value::Null).await;
    assert_eq!(history["data"].as_array().unwrap().len(), 5);
    assert_eq!(history["data"][0]["kind"], "resumed");
    assert!(history["data"][0]["actor"].as_str().unwrap().contains('@'));
    let revision = resumed["data"]["updated_at"].as_str().unwrap();
    assert_eq!(
        call(
            &h,
            &owner,
            "DELETE",
            &format!("{path}{}", expected(revision)),
            Value::Null
        )
        .await
        .0,
        204
    );
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_entries WHERE action LIKE 'warmup.%'")
            .fetch_one(h.db.pool())
            .await
            .unwrap();
    assert_eq!(audits, 6);
}

#[tokio::test]
async fn effective_limits_use_evidence_and_respect_node_permissions() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let owner = h.owner_token().await;
    let reader = h.token_with("vmta:read").await;
    let outsider = h.token_with("mail:read").await;
    let source = vmta(&h, "limit-source", "192.0.2.48").await;
    let path = format!("/sending-ips/{source}/limits");
    let node_path = format!("{path}?node_id=edge-a");
    let (status, empty) = call(&h, &owner, "GET", &path, Value::Null).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["data"]["allocation"]["mode"], "unknown");
    assert!(empty["data"]["allocation"]["parts"].is_null());
    assert_eq!(
        call(&h, &owner, "GET", &format!("{path}?node_id="), Value::Null)
            .await
            .0,
        400
    );

    h.exec(
        r#"INSERT INTO cluster_nodes (node_id, status, hostname, spool_paths, maintenance_since)
           VALUES ('edge-a', 'active', 'a.test', '{"data":"/d","meta":"/m"}', NULL),
                  ('edge-b', 'active', 'b.test', '{"data":"/d","meta":"/m"}', now())"#,
    )
    .await;
    let (status, reply) = call(
        &h,
        &owner,
        "POST",
        "/warmup-schedules",
        json!({"vmta_id": source, "plan": [120, 240]}),
    )
    .await;
    assert_eq!(status, 201, "{reply}");
    let schedule = reply["data"]["id"].as_str().unwrap();
    let (status, reply) = call(
        &h,
        &owner,
        "POST",
        &format!("/warmup-schedules/{schedule}/start"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(
        call(
            &h,
            &reader,
            "GET",
            &format!("/sending-ips/{source}"),
            Value::Null
        )
        .await
        .0,
        200
    );
    assert_eq!(call(&h, &outsider, "GET", &path, Value::Null).await.0, 403);
    assert_eq!(
        call(&h, &reader, "GET", &node_path, Value::Null).await.0,
        403
    );
    let read = || call(&h, &owner, "GET", &path, Value::Null);
    let (status, before) = read().await;
    assert_eq!(status, 200, "{before}");
    assert_eq!(before["data"]["allocation"]["parts"], 2);
    assert_eq!(before["data"]["allocation"]["adopted"], 0);
    assert!(before["data"]["usage"].is_null());
    let pending = before["data"]["limits"].as_array().unwrap();
    assert!(pending
        .iter()
        .any(|row| row["key"] == "daily_allowance" && row["configured"].as_f64() == Some(120.0)));
    assert!(before["data"]["observed_at"].is_string());
    let (status, redacted) = call(&h, &reader, "GET", &path, Value::Null).await;
    assert_eq!(status, 200, "{redacted}");
    assert!(redacted["data"]["allocation"]["nodes"].is_null());
    assert!(!redacted.to_string().contains("edge-a"));

    // Publish split policy and leave edge-b on it while the cluster switches to sharing.
    let (status, reply) = call(&h, &owner, "POST", "/kumo-config/apply", json!({})).await;
    assert_eq!(status, 200, "{reply}");
    h.exec(
        r#"UPDATE cluster_nodes
           SET adopted_snapshot = (SELECT v.snapshot FROM config_versions v
                                 JOIN config_state s ON s.version = v.version),
               adopted_format = 1, adopted_checksum = 'older' WHERE node_id = 'edge-b'"#,
    )
    .await;
    let (status, reply) = call(
        &h,
        &owner,
        "PUT",
        "/global-settings",
        json!({
            "bounce_domain": "", "suppression_ttl_secs": 2_592_000,
            "auto_suppress_hard_bounces": true, "soft_bounce_threshold": 5,
            "fbl_require_verification": true, "cluster_throttles": true,
        }),
    )
    .await;
    assert_eq!(status, 200, "{reply}");
    let (_, waiting) = read().await;
    assert_eq!(waiting["data"]["allocation"]["saved_shared"], true);
    assert_eq!(waiting["data"]["allocation"]["published_shared"], false);
    assert_eq!(waiting["data"]["allocation"]["parts"], 2);
    let (status, reply) = call(&h, &owner, "POST", "/kumo-config/apply", json!({})).await;
    assert_eq!(status, 200, "{reply}");
    h.exec(
        r#"UPDATE cluster_nodes
           SET adopted_snapshot = (SELECT v.snapshot FROM config_versions v
                                 JOIN config_state s ON s.version = v.version),
               adopted_format = 1, adopted_checksum = 'fixture' WHERE node_id = 'edge-a'"#,
    )
    .await;
    let (_, partial) = read().await;
    assert_eq!(partial["data"]["allocation"]["parts"], 2);
    assert_eq!(partial["data"]["allocation"]["adopted"], 1);
    assert_eq!(
        partial["data"]["allocation"]["nodes"][1]["adoption"],
        "different"
    );
    let (_, node) = call(&h, &owner, "GET", &node_path, Value::Null).await;
    assert_eq!(node["data"]["node_id"], "edge-a");
    assert!(node["data"]["limits"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["key"] == "connections" && row["applied"].as_f64() == Some(32.0)));
    h.exec(
        r#"UPDATE cluster_nodes
           SET adopted_snapshot = (SELECT adopted_snapshot FROM cluster_nodes WHERE node_id = 'edge-a'),
               adopted_format = 1, adopted_checksum = 'fixture' WHERE node_id = 'edge-b'"#,
    ).await;
    let (_, converged) = read().await;
    assert_eq!(converged["data"]["allocation"]["mode"], "shared");
    assert_eq!(converged["data"]["allocation"]["parts"], 1);
    assert_eq!(converged["data"]["allocation"]["adopted"], 2);
    h.valkey
        .send_modify(|state| state.problem = Some("private diagnostic wording".into()));
    let (_, outage) = read().await;
    assert_eq!(outage["data"]["valkey"], "degraded");
    assert!(outage["data"]["usage"].is_null());
    assert!(!outage.to_string().contains("private diagnostic"));
    assert_eq!(
        call(
            &h,
            &owner,
            "GET",
            &format!("{path}?node_id=missing"),
            Value::Null
        )
        .await
        .0,
        404
    );
    assert_eq!(
        call(
            &h,
            &owner,
            "GET",
            &format!("/sending-ips/{}/limits", uuid::Uuid::nil()),
            Value::Null
        )
        .await
        .0,
        404
    );
}

#[tokio::test]
async fn effective_limits_distinguish_shaping_and_disabled_sources() {
    let Some(h) = Harness::setup_with(|services| {
        services.policy = std::sync::Arc::new((*services.policy).clone().with_egress_tuning(
            false,
            Vec::new(),
            iris_core::EgressPathTuning::default(),
            iris_core::ShapingSettings {
                enabled: true,
                ..Default::default()
            },
        ));
    })
    .await
    else {
        return;
    };
    let t = h.owner_token().await;
    let source = vmta(&h, "shaped-source", "192.0.2.49").await;
    let path = format!("/sending-ips/{source}/limits");
    let (status, shaped) = call(&h, &t, "GET", &path, Value::Null).await;
    assert_eq!(status, 200, "{shaped}");
    assert!(shaped["data"]["schedule"].is_null());
    assert_eq!(shaped["data"]["allocation"]["mode"], "single");
    assert_eq!(shaped["data"]["allocation"]["parts"], 1);
    assert_eq!(shaped["data"]["allocation"]["participants"], 1);
    assert!(shaped["data"]["allocation"]["nodes"].is_null());
    assert!(shaped["data"]["limits"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("Traffic shaping"));
    h.exec("UPDATE vmtas SET enabled = false WHERE name = 'shaped-source'")
        .await;
    let (status, disabled) = call(&h, &t, "GET", &path, Value::Null).await;
    assert_eq!(status, 200, "{disabled}");
    assert_eq!(disabled["data"]["enabled"], false);
    assert!(disabled["data"]["limits"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("disabled"));
    assert!(disabled["data"]["usage"].is_null());
}
