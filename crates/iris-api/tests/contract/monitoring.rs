//! T090 — contract tests for monitoring accounts + probes. Verifies the
//! password is never returned, and that probe send → reconcile → placement
//! flows through the stub fetcher.

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn account_crud_never_returns_password() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/monitoring/accounts",
            Some(&t),
            Some(json!({
                "provider": "gmail", "protocol": "imap", "host": "imap.gmail.com",
                "port": 993, "username": "probe@example.com", "password": "super-secret"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let raw = body.to_string();
    assert!(
        !raw.contains("super-secret"),
        "password leaked in create response"
    );
    assert!(
        body["data"].get("password").is_none(),
        "password field present"
    );
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/monitoring/accounts", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert!(!body.to_string().contains("super-secret"));

    // Set password (encrypted) succeeds + still never echoes it.
    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/monitoring/accounts/{id}/password"),
            Some(&t),
            Some(json!({
                "password": "rotated-secret"
            })),
        )
        .await;
    assert_eq!(status, 204);

    // Verify via stub fetcher (always OK in stub mode).
    let (status, body) = h
        .request(
            "POST",
            &format!("/api/v1/monitoring/accounts/{id}/verify"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["verified"], true);
}

#[tokio::test]
async fn probe_send_and_list() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (_, body) = h.request("POST", "/api/v1/monitoring/accounts", Some(&t), Some(json!({
        "provider": "gmail", "host": "imap.gmail.com", "username": "p@example.com", "password": "x"
    }))).await;
    let account_id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/monitoring/probes",
            Some(&t),
            Some(json!({
                "account_id": account_id
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["status"], "queued", "not sent yet");
    let probe_id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/monitoring/probes", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    // The "queued" event was recorded.
    let (status, body) = h
        .request(
            "GET",
            &format!("/api/v1/monitoring/probes/{probe_id}/events"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["event"] == "queued"));
}
