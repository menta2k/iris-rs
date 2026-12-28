//! Spec 015: alert rules, incidents and silences.

use serde_json::{json, Value};

use crate::support::Harness;

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = (!body.is_null()).then_some(body);
    let path = format!("/api/v1/alerts{path}");
    let (status, body) = h.request(method, &path, Some(t), body).await;
    (status.as_u16(), body)
}

async fn get(h: &Harness, t: &str, path: &str) -> Value {
    let (status, body) = call(h, t, "GET", path, Value::Null).await;
    assert_eq!(status, 200, "{path}: {body}");
    body
}

async fn incident(h: &Harness, name: &str, state: &str, minutes: i32) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO alert_incidents (rule_id, rule_name, subject, state, severity, summary,
             started_at, opened_at, resolved_at)
         SELECT id, name, 'n1', $2, severity, 'Bad.', now() - make_interval(mins => $3), now(),
                CASE WHEN $2 = 'resolved' THEN now() END
         FROM alert_rules WHERE name = $1 RETURNING id",
    )
    .bind(name)
    .bind(state)
    .bind(minutes)
    .fetch_one(h.db.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn a_new_installation_has_rules_without_channels() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let viewer = h.token_for_role("viewer").await;
    let kinds = get(&h, &viewer, "/kinds").await;
    let kinds = kinds["data"].as_array().unwrap();
    let body = get(&h, &viewer, "/rules").await;
    let rules = body["data"].as_array().unwrap();
    assert_eq!((kinds.len(), rules.len()), (15, 15));
    for kind in kinds {
        let rule = rules.iter().find(|r| r["kind"] == kind["kind"]).unwrap();
        assert_eq!(
            (&rule["enabled"], &rule["channels"]),
            (&json!(true), &json!([]))
        );
        assert_eq!(
            rule["params"]["limit"].is_null(),
            kind["limit"].is_null(),
            "{rule}"
        );
        // What the migration wrote can be saved again unchanged.
        let owner = h.owner_token().await;
        let path = format!("/rules/{}", rule["id"].as_str().unwrap());
        let (status, same) = call(&h, &owner, "PATCH", &path, json!({})).await;
        assert_eq!((status, &same["data"]), (200, rule));
    }
    assert_eq!(body["meta"]["channels"], json!([]));
    let summary = get(&h, &viewer, "/summary").await;
    assert_eq!(
        summary["data"],
        json!({ "critical": 0, "warning": 0, "info": 0, "unacknowledged": 0 })
    );
}

#[tokio::test]
async fn rules_are_made_changed_and_deleted() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO notification_channels (id, name, kind, target)
         VALUES ('00000000-0000-0000-0000-000000000001', 'ops', 'email', 'secret-address@x.test')",
    )
    .await;
    let channel = "00000000-0000-0000-0000-000000000001";
    let new = json!({ "name": "Big queue", "kind": "queue_size", "params": { "limit": 5 },
        "channels": [channel], "repeat_secs": 3600 });
    let (status, body) = call(&h, &t, "POST", "/rules", new.clone()).await;
    assert_eq!(status, 201, "{body}");
    let rule = &body["data"];
    assert_eq!(
        (&rule["severity"], &rule["for_secs"]),
        (&json!("warning"), &json!(300))
    );
    let path = format!("/rules/{}", rule["id"].as_str().unwrap());
    assert_eq!(
        call(&h, &t, "POST", "/rules", new).await.0,
        409,
        "same name"
    );

    let meta = get(&h, &t, "/rules").await["meta"].clone();
    assert_eq!(
        meta["channels"],
        json!([{ "id": channel, "name": "ops", "enabled": true }])
    );

    let (status, body) = call(&h, &t, "PATCH", &path, json!({ "repeat_secs": null })).await;
    assert_eq!((status, &body["data"]["repeat_secs"]), (200, &Value::Null));
    assert_eq!(body["data"]["params"]["limit"], 5.0);
    for wrong in [
        json!({ "kind": "queue_age" }),
        json!({ "params": { "days": 3 } }),
        json!({ "params": { "limit": 0 } }),
        json!({ "channels": ["00000000-0000-0000-0000-000000000009"] }),
        json!({ "for_secs": -1 }),
        json!({ "name": " " }),
    ] {
        let (status, body) = call(&h, &t, "PATCH", &path, wrong.clone()).await;
        assert_eq!(status, 400, "{wrong}: {body}");
    }
    for wrong in [
        json!({ "name": "x" }),
        json!({ "name": "x", "kind": "queue_size", "for_secs": 90_000 }),
    ] {
        assert_eq!(call(&h, &t, "POST", "/rules", wrong).await.0, 400);
    }

    let id = incident(&h, "Big queue", "open", 5).await;
    assert_eq!(call(&h, &t, "DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(call(&h, &t, "DELETE", &path, Value::Null).await.0, 404);
    let ended = get(&h, &t, &format!("/incidents/{id}")).await;
    assert_eq!(ended["data"]["state"], "resolved");
    assert_eq!(
        (&ended["data"]["rule"], &ended["data"]["rule_id"]),
        (&json!("Big queue"), &Value::Null)
    );
    assert_eq!(ended["data"]["events"][0]["text"], "The rule was deleted.");
}

#[tokio::test]
async fn an_incident_is_handled_and_shows_what_was_changed() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO config_versions (created_at, author, note, revision, init_checksum, snapshot, content, policy_format, epoch)
         SELECT now() - v.ago, 'kim', v.note, 'r', '', '{}', '', 1, 0
         FROM (VALUES (interval '2 days', 'old'), (interval '20 minutes', 'new limits')) v(ago, note)",
    )
    .await;
    h.exec(
        "INSERT INTO audit_entries (occurred_at, actor_email, action, target_type, target_id, success)
         VALUES (now() - interval '15 minutes', 'kim', 'cluster_node.maintenance_start', 'cluster_node', 'n2', true)",
    )
    .await;
    let id = incident(&h, "Node not seen", "open", 10).await;
    incident(&h, "Queue too large", "resolved", 5).await;
    incident(&h, "Queue too large", "pending", 1).await;

    let list = get(&h, &t, "/incidents").await;
    assert_eq!(
        (&list["meta"]["total"], &list["data"][0]["id"]),
        (&json!(2), &json!(id))
    );
    assert_eq!(
        get(&h, &t, "/incidents?state=pending").await["meta"]["total"],
        1
    );
    assert_eq!(
        get(&h, &t, "/incidents?severity=critical").await["meta"]["total"],
        1
    );
    assert_eq!(
        call(&h, &t, "GET", "/incidents?state=x", Value::Null)
            .await
            .0,
        400
    );

    let path = format!("/incidents/{id}");
    let acknowledge = format!("{path}/acknowledge");
    let (status, body) = call(&h, &t, "POST", &acknowledge, Value::Null).await;
    assert_eq!(status, 200);
    assert!(body["data"]["acknowledged_by"].is_string());
    assert_eq!(call(&h, &t, "POST", &acknowledge, Value::Null).await.0, 409);
    let note = |text: &str| json!({ "text": text });
    let notes = format!("{path}/notes");
    assert_eq!(call(&h, &t, "POST", &notes, note("Disk full")).await.0, 204);
    assert_eq!(call(&h, &t, "POST", &notes, note(" ")).await.0, 400);
    assert_eq!(
        call(&h, &t, "POST", &notes, note(&"x".repeat(1_001)))
            .await
            .0,
        400
    );
    assert_eq!(
        call(&h, &t, "POST", "/incidents/999/notes", note("x"))
            .await
            .0,
        404
    );
    assert_eq!(
        call(&h, &t, "GET", "/incidents/999", Value::Null).await.0,
        404
    );

    let shown = get(&h, &t, &path).await["data"].clone();
    let kinds: Vec<_> = shown["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["kind"])
        .collect();
    assert_eq!(kinds, ["acknowledged", "note"]);
    let context = shown["context"].as_array().unwrap();
    let texts: Vec<_> = context
        .iter()
        .map(|c| c["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        [
            "Version 2 was applied by kim: new limits",
            "n2 was put in maintenance by kim"
        ]
    );
    assert_eq!(
        (&context[0]["kind"], &context[0]["version"]),
        (&json!("config_version"), &json!(2))
    );
}

#[tokio::test]
async fn silences_are_made_and_ended() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let until = |hours: i64| (chrono::Utc::now() + chrono::Duration::hours(hours)).to_rfc3339();
    let silence = json!({ "subject": "n1", "until": until(2), "reason": "New disk" });
    let (status, body) = call(&h, &t, "POST", "/silences", silence).await;
    assert_eq!(status, 201, "{body}");
    let path = format!("/silences/{}", body["data"]["id"].as_str().unwrap());
    let unknown = json!({ "rule_id": "00000000-0000-0000-0000-000000000009", "until": until(2), "reason": "x" });
    assert_eq!(call(&h, &t, "POST", "/silences", unknown).await.0, 404);
    for wrong in [
        json!({ "until": until(2), "reason": "x" }),
        json!({ "subject": "n1", "until": until(-1), "reason": "x" }),
        json!({ "subject": "n1", "until": until(24 * 31), "reason": "x" }),
        json!({ "subject": "n1", "until": until(2), "reason": "" }),
    ] {
        assert_eq!(call(&h, &t, "POST", "/silences", wrong).await.0, 400);
    }
    assert_eq!(
        get(&h, &t, "/silences").await["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(call(&h, &t, "DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(call(&h, &t, "DELETE", &path, Value::Null).await.0, 404);
    assert_eq!(get(&h, &t, "/silences").await["data"], json!([]));

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_entries WHERE action LIKE 'alert%' ORDER BY occurred_at",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    assert_eq!(actions, ["alert_silence.create", "alert_silence.end"]);
}

#[tokio::test]
async fn only_operators_change_anything() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let other = h.token_with("dashboard:read").await;
    let nil = "00000000-0000-0000-0000-000000000000";
    for path in [
        "/kinds",
        "/rules",
        "/incidents",
        "/incidents/1",
        "/silences",
        "/summary",
    ] {
        assert_eq!(
            call(&h, &other, "GET", path, Value::Null).await.0,
            403,
            "{path}"
        );
    }
    for role in ["viewer", "security_admin"] {
        let t = h.token_for_role(role).await;
        get(&h, &t, "/incidents").await;
        for (method, path, body) in [
            ("POST", "/rules".to_string(), json!({})),
            ("PATCH", format!("/rules/{nil}"), json!({})),
            ("DELETE", format!("/rules/{nil}"), Value::Null),
            ("POST", "/incidents/1/acknowledge".into(), Value::Null),
            ("POST", "/incidents/1/notes".into(), json!({ "text": "x" })),
            (
                "POST",
                "/silences".into(),
                json!({ "until": "2030-01-01T00:00:00Z", "reason": "x" }),
            ),
            ("DELETE", format!("/silences/{nil}"), Value::Null),
        ] {
            assert_eq!(
                call(&h, &t, method, &path, body).await.0,
                403,
                "{role} {path}"
            );
        }
    }
    let operator = h.token_for_role("operator").await;
    let (status, _) = call(
        &h,
        &operator,
        "POST",
        "/incidents/1/acknowledge",
        Value::Null,
    )
    .await;
    assert_eq!(status, 404);
}
