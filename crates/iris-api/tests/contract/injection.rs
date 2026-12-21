//! T109 + T110 — injection credential CRUD (password never returned) and the
//! GreenArrow-compatible injection endpoint (valid accepted, invalid/disabled
//! rejected).

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn credential_crud_never_returns_password() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h.request("POST", "/api/v1/injection-credentials", Some(&t), Some(json!({
        "name": "campaign-sender", "username": "ga-user", "password": "inject-secret", "max_recipients": 50
    }))).await;
    assert_eq!(status, 201, "{body}");
    assert!(
        !body.to_string().contains("inject-secret"),
        "password leaked"
    );
    assert!(body["data"].get("password").is_none());
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/injection-credentials", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert!(!body.to_string().contains("inject-secret"));

    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/injection-credentials/{id}/password"),
            Some(&t),
            Some(json!({
                "password": "rotated"
            })),
        )
        .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn injection_authenticates_credential() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (_, body) = h
        .request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&t),
            Some(json!({
                "name": "c", "username": "sender1", "password": "pw1", "max_recipients": 2
            })),
        )
        .await;
    let id = body["data"]["id"].as_str().unwrap().to_string();

    // Valid credential → accepted (no session token required).
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({
                "username": "sender1", "password": "pw1", "recipients": ["a@x.com"]
            })),
        )
        .await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["data"]["accepted"], true);

    // Wrong password → 401.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({
                "username": "sender1", "password": "nope", "recipients": ["a@x.com"]
            })),
        )
        .await;
    assert_eq!(status, 401);

    // Too many recipients → 400.
    let (status, _) = h.request("POST", "/api/v1/inject", None, Some(json!({
        "username": "sender1", "password": "pw1", "recipients": ["a@x.com", "b@x.com", "c@x.com"]
    }))).await;
    assert_eq!(status, 400);

    // Disabled credential → 401.
    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/injection-credentials/{id}/enabled"),
            Some(&t),
            Some(json!({
                "enabled": false
            })),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({
                "username": "sender1", "password": "pw1", "recipients": ["a@x.com"]
            })),
        )
        .await;
    assert_eq!(status, 401);
}
