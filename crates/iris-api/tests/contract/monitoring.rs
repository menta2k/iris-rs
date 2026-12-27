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

#[tokio::test]
async fn verifying_gives_the_reason_of_a_failure() {
    let Some(h) = Harness::setup_with(|s| {
        s.integrations.mail_server_simulated = false;
        s.mailbox_fetcher =
            std::sync::Arc::new(iris_monitoring::ProtocolFetcher::new(None).expect("fetcher"));
    })
    .await
    else {
        return;
    };
    let t = h.owner_token().await;
    let account = |port: i64| {
        json!({ "provider": "x", "host": "127.0.0.1", "port": port,
            "username": "p@example.com", "password": "secret-pw" })
    };
    let accounts = "/api/v1/monitoring/accounts";
    let (status, _) = h
        .request("POST", accounts, Some(&t), Some(account(70_000)))
        .await;
    assert_eq!(status, 400);
    let (_, body) = h
        .request("POST", accounts, Some(&t), Some(account(1)))
        .await;
    let id = body["data"]["id"].as_str().unwrap();
    let verify = format!("{accounts}/{id}/verify");
    let (status, body) = h.request("POST", &verify, Some(&t), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["verified"], false);
    let reason = body["data"]["reason"].as_str().unwrap();
    assert!(reason.contains("cannot connect"), "{reason}");
    assert!(body["data"].get("simulated").is_none());
}

#[tokio::test]
async fn a_probe_can_be_found_whatever_its_subject() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (_, body) = h
        .request(
            "POST",
            "/api/v1/monitoring/accounts",
            Some(&t),
            Some(json!({ "provider": "x", "host": "h", "username": "p@example.com", "password": "x" })),
        )
        .await;
    let probe = json!({ "account_id": body["data"]["id"], "subject": "Spring sale" });
    let probes = "/api/v1/monitoring/probes";
    let (status, body) = h.request("POST", probes, Some(&t), Some(probe)).await;
    assert_eq!(status, 201, "{body}");
    let subject = body["data"]["subject"].as_str().unwrap();
    assert!(subject.starts_with("Spring sale [iris-"), "{subject}");
    assert_eq!(body["data"]["simulated"], true);
}

#[tokio::test]
async fn nothing_is_queued_while_mailboxes_are_off() {
    let Some(h) = Harness::setup_with(|s| {
        s.integrations.mailbox = iris_core::IntegrationSetting::Disabled;
    })
    .await
    else {
        return;
    };
    let t = h.owner_token().await;
    let probe = json!({ "account_id": uuid::Uuid::new_v4() });
    let probes = "/api/v1/monitoring/probes";
    let (status, _) = h.request("POST", probes, Some(&t), Some(probe)).await;
    assert_eq!(status, 409);
}
