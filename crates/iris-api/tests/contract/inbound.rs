//! T082 — contract tests for inbound routes + rspamd results.

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn inbound_route_crud_and_validation() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h.request("POST", "/api/v1/inbound-routes", Some(&t), Some(json!({
        "domain": "mail.example.com", "kind": "webhook", "destination": "https://hook.example/in", "spam_scan": "enforce"
    }))).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["type"], "webhook");
    assert_eq!(body["data"]["spam_scan"], "enforce");
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/inbound-routes", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    // Invalid type rejected.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inbound-routes",
            Some(&t),
            Some(json!({
                "domain": "x.example", "kind": "bogus"
            })),
        )
        .await;
    assert_eq!(status, 400);

    let (status, _) = h
        .request(
            "DELETE",
            &format!("/api/v1/inbound-routes/{id}"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn rspamd_results_listing() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec("INSERT INTO rspamd_filter_results (message_id, score, action) VALUES ('<m1@x>', 9.1, 'reject')").await;

    let (status, body) = h
        .request("GET", "/api/v1/rspamd-results", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["message_id"], "<m1@x>");
    assert_eq!(body["data"][0]["action"], "reject");
}
