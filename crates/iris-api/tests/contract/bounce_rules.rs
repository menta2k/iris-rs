//! Spec 018 US3 — contract tests for the operator's bounce rules.

use serde_json::{json, Value};

use crate::support::Harness;

const RULES: &str = "/api/v1/bounce-rules";

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = (!body.is_null()).then_some(body);
    let (status, body) = h
        .request(method, &format!("{RULES}{path}"), Some(t), body)
        .await;
    (status.as_u16(), body)
}

async fn create(h: &Harness, t: &str, body: Value) -> String {
    let (status, body) = call(h, t, "POST", "", body).await;
    assert_eq!(status, 201, "{body}");
    body["data"]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn rules_are_made_changed_ordered_and_removed() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = call(&h, &t, "GET", "", Value::Null).await;
    assert_eq!(
        (status, &body["data"]),
        (200, &json!([])),
        "none are built in"
    );
    let (status, _) = call(&h, &t, "POST", "/reset", Value::Null).await;
    assert!(status == 404 || status == 405, "{status}");

    let full = json!({ "pattern": "mailbox full", "action": "suppress", "min_attempts": 3,
        "suppress_ttl": 86_400, "note": "come back later" });
    let a = create(&h, &t, full).await;
    let b = create(&h, &t, json!({ "pattern": "5.7.*", "action": "ignore" })).await;
    for bad in [
        json!({ "pattern": "5.7.*" }),
        json!({ "action": "ignore" }),
        json!({ "pattern": "x", "action": "ignore" }),
        json!({ "pattern": "full", "action": "retry" }),
        json!({ "pattern": "full", "action": "ignore", "min_attempts": 0 }),
        json!({ "pattern": "full", "action": "ignore", "position": 1 }),
    ] {
        let (status, _) = call(&h, &t, "POST", "", bad.clone()).await;
        assert!(status == 400 || status == 422, "{bad}: {status}");
    }

    // What is left out stays; null means "as in Global settings".
    let (status, body) = call(
        &h,
        &t,
        "PATCH",
        &format!("/{a}"),
        json!({ "enabled": false }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["suppress_ttl"], 86_400);
    assert_eq!(body["data"]["enabled"], false);
    let (_, body) = call(
        &h,
        &t,
        "PATCH",
        &format!("/{a}"),
        json!({ "suppress_ttl": null }),
    )
    .await;
    assert_eq!(body["data"]["suppress_ttl"], Value::Null);
    assert_eq!(body["data"]["pattern"], "mailbox full");

    let (status, body) = call(&h, &t, "PUT", "/order", json!({ "ids": [b, a] })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["pattern"], "5.7.*");
    let (status, _) = call(&h, &t, "PUT", "/order", json!({ "ids": [a] })).await;
    assert_eq!(status, 409);

    assert_eq!(
        call(&h, &t, "DELETE", &format!("/{b}"), Value::Null)
            .await
            .0,
        204
    );
    assert_eq!(
        call(&h, &t, "DELETE", &format!("/{b}"), Value::Null)
            .await
            .0,
        404
    );
    let (_, body) = call(&h, &t, "GET", "", Value::Null).await;
    assert_eq!(body["data"][0]["position"], 1);

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_entries WHERE action LIKE 'bounce_rule.%' ORDER BY occurred_at",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    assert_eq!(
        actions,
        ["create", "create", "update", "update", "reorder", "delete"]
            .map(|a| format!("bounce_rule.{a}"))
    );
}

#[tokio::test]
async fn an_answer_can_be_tested_and_a_rule_takes_effect() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let blocked = json!({ "response": "550 5.7.1 blocked" });
    let (status, body) = call(&h, &t, "POST", "/test", blocked.clone()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (&body["data"]["rule"], &body["data"]["action"]),
        (&Value::Null, &json!("none"))
    );

    create(&h, &t, json!({ "pattern": "5.7.1", "action": "suppress" })).await;
    let (_, body) = call(&h, &t, "POST", "/test", blocked).await;
    assert_eq!(body["data"]["action"], "suppress");
    assert_eq!(body["data"]["rule"]["position"], 1);
    assert!(body["data"]["explanation"]
        .as_str()
        .unwrap()
        .starts_with("Rule 1 decides."));

    // The same decision for a bounce message handed over.
    let dsn = json!({ "verp": "b+a=x.test@bounce.test",
        "raw": "Action: failed\nStatus: 5.7.1\nDiagnostic-Code: smtp; 550 5.7.1 blocked\n" });
    let (status, body) = h
        .request("POST", "/api/v1/dsn-messages/ingest", Some(&t), Some(dsn))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["suppressed"], true, "{body}");
    let uri = "/api/v1/suppressions/lookup?address=a@x.test";
    let (_, body) = h.request("GET", uri, Some(&t), None).await;
    assert_eq!(body["data"]["entries"][0]["reason"], "rule: 5.7.1");

    let (status, _) = call(&h, &t, "POST", "/test", json!({ "response": " " })).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn reading_allows_testing_but_no_changes() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.token_with("suppression:read").await;
    let test = json!({ "response": "550 no" });
    assert_eq!(call(&h, &t, "POST", "/test", test).await.0, 200);
    let new = json!({ "pattern": "full", "action": "ignore" });
    assert_eq!(call(&h, &t, "POST", "", new).await.0, 403);
    assert_eq!(
        call(&h, &t, "PUT", "/order", json!({ "ids": [] })).await.0,
        403
    );
    let t = h.token_with("mail:read").await;
    assert_eq!(call(&h, &t, "GET", "", Value::Null).await.0, 403);
}

#[tokio::test]
async fn previews_an_unsaved_rule_without_mutating_rules_or_revealing_sample_text() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let write = h.token_with("suppression:write").await;
    let mail = h.token_with("mail:read").await;
    h.exec(
        "INSERT INTO mail_records (kumo_id, type, recipient, response) VALUES
        ('preview-1','Bounce','secret@example.test','552 mailbox full'),
        ('preview-2','Bounce','other@example.test','550 5.1.1 user unknown'),
        ('preview-3','Delivery','ignored@example.test','552 mailbox full')",
    )
    .await;
    let path = "/api/v1/bounce-rules/preview";
    let draft = serde_json::json!({"days":7,"rule":{"pattern":"mailbox full","action":"assign","cause":"mailbox_missing"}});
    for denied in [&write, &mail] {
        assert_eq!(
            h.request("POST", path, Some(denied), Some(draft.clone()))
                .await
                .0,
            403
        );
    }
    let before = h
        .request("GET", "/api/v1/bounce-rules", Some(&owner), None)
        .await
        .1;
    let (status, reply) = h.request("POST", path, Some(&owner), Some(draft)).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["data"]["sampled"], 2);
    assert_eq!(reply["data"]["changed"], 1);
    assert_eq!(reply["data"]["unchanged"], 1);
    assert_eq!(reply["data"]["cause_changed"], 1);
    assert!(!reply.to_string().contains("example.test"));
    assert!(!reply.to_string().contains("mailbox full"));
    assert_eq!(
        h.request("GET", "/api/v1/bounce-rules", Some(&owner), None)
            .await
            .1,
        before
    );
}

#[tokio::test]
async fn preview_replaces_an_existing_rule_only_in_memory_and_checks_invalid_drafts() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;
    h.exec(
        "INSERT INTO mail_records (kumo_id, type, recipient, response) VALUES
        ('preview-existing','Bounce','person@example.test','552 mailbox full')",
    )
    .await;
    let (created, original) = call(
        &h,
        &token,
        "POST",
        "",
        json!({"pattern":"mailbox full", "action":"ignore"}),
    )
    .await;
    assert_eq!(created, 201);
    let id = original["data"]["id"].as_str().unwrap();
    let preview = "/preview";
    for (body, status) in [
        (
            json!({"days": 0, "rule": {"pattern":"mailbox full", "action":"ignore"}}),
            400,
        ),
        (json!({"days": 7, "rule": {"pattern":"mailbox full"}}), 400),
        (
            json!({"days": 7, "id":"00000000-0000-0000-0000-000000000000", "rule": {"enabled":false}}),
            404,
        ),
    ] {
        let (actual, reply) = call(&h, &token, "POST", preview, body).await;
        assert_eq!(actual, status, "{reply}");
    }
    let (status, reply) = call(
        &h,
        &token,
        "POST",
        preview,
        json!({"days":7, "id":id, "rule":{"action":"suppress","min_attempts":2}}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(reply["data"]["cause_changed"], 0);
    assert_eq!(reply["data"]["action_changed"], 1);
    let (_, after) = call(&h, &token, "GET", "", Value::Null).await;
    assert_eq!(after["data"][0], original["data"]);
}
