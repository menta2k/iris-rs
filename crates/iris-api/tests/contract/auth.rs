//! T032 — contract tests for `/auth/*`, asserting the shapes from
//! `contracts/openapi.yaml` and the login → MFA → session flow.

use serde_json::json;

use crate::support::{Harness, OWNER_EMAIL, OWNER_PASSWORD};

#[tokio::test]
async fn login_rejects_bad_credentials() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    h.owner_token().await; // ensure the owner exists

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({ "email": OWNER_EMAIL, "password": "wrong-password-xx" })),
        )
        .await;
    assert_eq!(status, 401, "bad password must be 401");
    assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
}

#[tokio::test]
async fn login_completes_without_mfa() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    h.auth
        .ensure_bootstrap_owner(OWNER_EMAIL, OWNER_PASSWORD)
        .await
        .unwrap();

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({ "email": OWNER_EMAIL, "password": OWNER_PASSWORD })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["mfa_required"], false);
    assert!(
        body["token"].is_string(),
        "expected a session token, got {body}"
    );
    assert!(body["mfa_token"].is_null());
}

#[tokio::test]
async fn me_returns_identity_and_permissions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    let (status, body) = h
        .request("GET", "/api/v1/auth/me", Some(&token), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["email"], OWNER_EMAIL);
    assert!(body["roles"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r == "owner"));
    // owner holds the wildcard permission
    assert!(body["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p == "*"));
}

#[tokio::test]
async fn me_requires_a_session() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let (status, _) = h.request("GET", "/api/v1/auth/me", None, None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn mfa_enroll_confirm_then_login_requires_second_factor() {
    use iris_auth::totp;
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    // Enroll → returns a secret + otpauth URI.
    let (status, body) = h
        .request("POST", "/api/v1/auth/mfa/enroll", Some(&token), None)
        .await;
    assert_eq!(status, 200);
    let secret = body["data"]["secret"].as_str().expect("secret").to_string();
    assert!(body["data"]["otpauth_uri"]
        .as_str()
        .unwrap()
        .starts_with("otpauth://"));

    // Confirm with a live code.
    let code = totp::current_code(&secret).unwrap();
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/auth/mfa/confirm",
            Some(&token),
            Some(json!({ "code": code })),
        )
        .await;
    assert_eq!(status, 200);

    // Now a fresh login must demand the second factor.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({ "email": OWNER_EMAIL, "password": OWNER_PASSWORD })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["mfa_required"], true);
    let mfa_token = body["mfa_token"].as_str().expect("mfa_token").to_string();
    assert!(body["token"].is_null());

    // Exchange the mfa_token + code for a full session.
    let code = totp::current_code(&secret).unwrap();
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/auth/mfa/verify",
            None,
            Some(json!({ "mfa_token": mfa_token, "code": code })),
        )
        .await;
    assert_eq!(status, 200, "mfa verify failed: {body}");
    assert!(body["token"].is_string());
}
