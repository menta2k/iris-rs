//! Spec 018 US1/US2 — contract tests for the suppression list.

use serde_json::{json, Value};

use crate::support::Harness;

const LIST: &str = "/api/v1/suppressions";

async fn get(h: &Harness, token: &str, path: &str) -> (u16, Value) {
    let (status, body) = h
        .request("GET", &format!("{LIST}{path}"), Some(token), None)
        .await;
    (status.as_u16(), body)
}

async fn import(h: &Harness, token: &str, query: &str, list: &str) -> (u16, Value) {
    let uri = format!("{LIST}/import{query}");
    let (status, body) = h
        .request("POST", &uri, Some(token), Some(list.into()))
        .await;
    (status.as_u16(), body)
}

/// What was recorded about the suppression list.
async fn audit(h: &Harness) -> Vec<(String, Value)> {
    sqlx::query_as(
        "SELECT action, detail FROM audit_entries WHERE action LIKE 'suppression.%' ORDER BY occurred_at",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn a_lookup_says_whether_and_why() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO suppression_entries (address, reason, source) VALUES ('a@x.test', 'hard-bounce', 'log')",
    )
    .await;
    h.exec(
        "INSERT INTO mail_records (kumo_id, type, recipient, response) VALUES ('k', 'Bounce', 'a@x.test', '550 no such user')",
    )
    .await;
    let (status, body) = get(&h, &t, "/lookup?address=A@x.test").await;
    let d = &body["data"];
    assert_eq!((status, &d["suppressed"]), (200, &json!(true)), "{body}");
    assert_eq!(d["entries"][0]["source"], "log");
    assert_eq!(d["cause"]["response"], "550 no such user");
    assert_eq!(d["recent"].as_array().unwrap().len(), 1);

    let (_, body) = get(&h, &t, "/lookup?address=b@x.test").await;
    assert_eq!(body["data"]["suppressed"], false);
    for bad in ["", "a", "a@b", "a%00@x.test"] {
        let (status, _) = get(&h, &t, &format!("/lookup?address={bad}")).await;
        assert_eq!(status, 400, "{bad}");
    }

    // What receivers answered is part of Mail Logs.
    let t = h.token_with("suppression:read").await;
    let (status, body) = get(&h, &t, "/lookup?address=a@x.test").await;
    let d = &body["data"];
    assert_eq!((status, &d["suppressed"]), (200, &json!(true)));
    assert_eq!(
        (&d["mail_visible"], &d["cause"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(d["recent"], json!([]));
}

#[tokio::test]
async fn an_expired_entry_is_no_suppression() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO suppression_entries (address, reason, source, expires_at)
         VALUES ('a@x.test', 'r', 'log', now() - interval '1 hour')",
    )
    .await;
    let (_, body) = get(&h, &t, "/lookup?address=a@x.test").await;
    assert_eq!(body["data"]["suppressed"], false);
    assert_eq!(body["data"]["entries"][0]["active"], false);
    assert_eq!(get(&h, &t, "?state=active").await.1["meta"]["total"], 0);
    assert_eq!(get(&h, &t, "?state=expired").await.1["meta"]["total"], 1);
    assert_eq!(get(&h, &t, "?state=other").await.0, 400);
}

#[tokio::test]
async fn a_list_is_imported_and_exported() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let list = "email;reason\na@x.test;=left\nnobody;x\nA@x.test;twice\nb@x.test;\n";
    let (status, body) = import(&h, &t, "", list).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["data"],
        json!({ "added": 2, "updated": 0, "unchanged": 1, "refused": 1,
            "errors": [{ "line": 3, "reason": "no address" }] })
    );
    let (_, body) = import(&h, &t, "?replace=true", "a@x.test\n").await;
    assert_eq!(body["data"]["updated"], 1, "{body}");
    let (status, _) = import(&h, &t, "", "name,phone\nx,1\n").await;
    assert_eq!(status, 400);

    let (status, csv) = get(&h, &t, "/export?search=b@x").await;
    let csv = csv.as_str().unwrap().to_string();
    let mut lines = csv.lines();
    assert_eq!(status, 200);
    assert_eq!(
        lines.next(),
        Some(r#""address","mailclass","reason","source","expires_at","created_at""#)
    );
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with(r#""b@x.test","","import","import","","#),
        "{csv}"
    );
    assert_eq!(lines.next(), None);

    // Numbers are recorded, not addresses.
    let entries = audit(&h).await;
    let actions: Vec<_> = entries.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(
        actions,
        [
            "suppression.import",
            "suppression.import",
            "suppression.export"
        ]
    );
    assert_eq!(entries[0].1["added"], 2);
    assert_eq!(entries[2].1["entries"], 1);
    assert!(!format!("{entries:?}").contains("x.test"));
}

#[tokio::test]
async fn changes_by_hand_are_checked_and_recorded() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for bad in ["nobody", "a b@x.test", "a@x"] {
        let body = json!({ "address": bad });
        let (status, _) = h.request("POST", LIST, Some(&t), Some(body)).await;
        assert_eq!(status, 400, "{bad}");
    }
    let body = json!({ "address": " a@x.test " });
    let (status, body) = h.request("POST", LIST, Some(&t), Some(body)).await;
    assert_eq!(
        (status.as_u16(), &body["data"]["address"]),
        (201, &json!("a@x.test"))
    );
    let uri = format!("{LIST}/{}", body["data"]["id"].as_str().unwrap());
    let (status, _) = h.request("DELETE", &uri, Some(&t), None).await;
    assert_eq!(status, 204);
    let actions: Vec<_> = audit(&h).await.into_iter().map(|(a, _)| a).collect();
    assert_eq!(actions, ["suppression.create", "suppression.delete"]);
}

#[tokio::test]
async fn reading_does_not_allow_importing() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.token_with("suppression:read").await;
    assert_eq!(import(&h, &t, "", "a@x.test\n").await.0, 403);
    assert_eq!(get(&h, &t, "/export").await.0, 200);
    let t = h.token_with("mail:read").await;
    assert_eq!(get(&h, &t, "/export").await.0, 403);
    assert_eq!(get(&h, &t, "/lookup?address=a@x.test").await.0, 403);
}

#[tokio::test]
async fn lookup_only_shows_recorded_decisions_for_the_address_and_domain() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let suppression = h.token_with("suppression:read").await;
    let mail = h.token_with("mail:read").await;
    h.exec(
        "INSERT INTO cause_events (cause, target, kind, failures, step) VALUES
        ('mailbox_full','person@example.test','would',3,1),
        ('domain_missing','@example.test','suppressed',1,1),
        ('mailbox_full','other@example.test','would',3,1)",
    )
    .await;
    let uri = "/api/v1/suppressions/lookup?address=person%40example.test";
    let (status, reply) = h.request("GET", uri, Some(&suppression), None).await;
    assert_eq!(status, 200);
    let list = reply["data"]["decisions"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|entry| entry["target"] == "@example.test"));
    assert!(!reply.to_string().contains("other@example.test"));
    assert_eq!(reply["data"]["mail_visible"], false);
    assert_eq!(h.request("GET", uri, Some(&mail), None).await.0, 403);
}
