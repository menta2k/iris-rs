//! T118 — secret-leak audit (SC-007). Create every resource that stores a
//! secret with a distinctive plaintext, then sweep the read endpoints and
//! assert none of those plaintexts ever appears in a response body.

use serde_json::json;

use crate::support::Harness;

const SECRETS: &[&str] = &["LEAK-monitoring-pw", "LEAK-injection-pw"];

#[tokio::test]
async fn no_secret_appears_in_any_response() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Monitoring account (encrypted mailbox password).
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/monitoring/accounts",
            Some(&t),
            Some(json!({
                "provider": "gmail", "host": "imap.gmail.com", "username": "leak@example.com",
                "password": "LEAK-monitoring-pw"
            })),
        )
        .await;
    assert_eq!(status, 201);

    // Injection credential (encrypted injection password).
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&t),
            Some(json!({
                "name": "leak", "username": "leak-user", "password": "LEAK-injection-pw"
            })),
        )
        .await;
    assert_eq!(status, 201);

    // DKIM domain (generates + encrypts a private key — the response must not
    // contain a PEM private key body).
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/dkim-domains",
            Some(&t),
            Some(json!({
                "domain": "leak.example.com", "selector": "default"
            })),
        )
        .await;
    assert!(
        status == 201 || status == 200,
        "dkim create status {status}"
    );

    // Sweep read endpoints.
    let endpoints = [
        "/api/v1/monitoring/accounts",
        "/api/v1/injection-credentials",
        "/api/v1/dkim-domains",
    ];
    for ep in endpoints {
        let (status, body) = h.request("GET", ep, Some(&t), None).await;
        assert_eq!(status, 200, "{ep}");
        let raw = body.to_string();
        for secret in SECRETS {
            assert!(!raw.contains(secret), "secret {secret} leaked in {ep}");
        }
        assert!(!raw.contains("PRIVATE KEY"), "private key leaked in {ep}");
        assert!(
            !raw.contains("\"password\""),
            "password field present in {ep}"
        );
    }
}
