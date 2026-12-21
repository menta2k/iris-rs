//! T033 — contract tests for `/users`, `/users/{id}`, `/roles`, `/audit`,
//! including the RBAC 403 path and last-owner safety.

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn list_users_and_create() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    // Initially just the owner.
    let (status, body) = h.request("GET", "/api/v1/users", Some(&token), None).await;
    assert_eq!(status, 200);
    assert_eq!(body["meta"]["total"], 1);

    // Create an operator.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/users",
            Some(&token),
            Some(json!({
                "email": "op@example.com",
                "password": "another good password",
                "roles": ["operator"],
            })),
        )
        .await;
    assert_eq!(status, 201, "create user: {body}");
    assert_eq!(body["data"]["email"], "op@example.com");
    assert_eq!(body["data"]["roles"][0], "operator");

    let (_, body) = h.request("GET", "/api/v1/users", Some(&token), None).await;
    assert_eq!(body["meta"]["total"], 2);
}

#[tokio::test]
async fn roles_lists_builtins_with_permissions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    let (status, body) = h.request("GET", "/api/v1/roles", Some(&token), None).await;
    assert_eq!(status, 200);
    let names: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    for expected in ["owner", "operator", "security_admin", "viewer"] {
        assert!(
            names.contains(&expected),
            "missing built-in role {expected}"
        );
    }
    let owner = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "owner")
        .unwrap();
    assert_eq!(owner["permissions"][0], "*");
}

#[tokio::test]
async fn viewer_cannot_create_users_403() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    // Create a viewer, then get a viewer session.
    h.request(
        "POST",
        "/api/v1/users",
        Some(&token),
        Some(json!({ "email": "viewer@example.com", "password": "viewer password x", "roles": ["viewer"] })),
    )
    .await;
    let viewer_token = match h
        .auth
        .login("viewer@example.com", "viewer password x")
        .await
        .unwrap()
    {
        iris_auth::LoginResult::Complete { token } => token,
        iris_auth::LoginResult::MfaRequired { .. } => unreachable!(),
    };

    // viewer has user:read but not user:write → create is 403.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/users",
            Some(&viewer_token),
            Some(json!({ "email": "x@example.com", "password": "nope nope nope", "roles": [] })),
        )
        .await;
    assert_eq!(status, 403);
    assert_eq!(body["error"]["code"], "PERMISSION_DENIED");

    // but viewer CAN list users (user:read).
    let (status, _) = h
        .request("GET", "/api/v1/users", Some(&viewer_token), None)
        .await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn cannot_disable_last_owner() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    let (_, body) = h.request("GET", "/api/v1/users", Some(&token), None).await;
    let owner_id = body["data"][0]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request(
            "PATCH",
            &format!("/api/v1/users/{owner_id}"),
            Some(&token),
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, 409, "last owner must not be disabled: {body}");
    assert_eq!(body["error"]["code"], "CONFLICT");
}

#[tokio::test]
async fn audit_log_records_privileged_actions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;

    // A create produces an audit entry.
    h.request(
        "POST",
        "/api/v1/users",
        Some(&token),
        Some(json!({ "email": "audited@example.com", "password": "audit me please", "roles": [] })),
    )
    .await;

    let (status, body) = h.request("GET", "/api/v1/audit", Some(&token), None).await;
    assert_eq!(status, 200);
    let actions: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert!(
        actions.contains(&"user.create"),
        "audit should record user.create, got {actions:?}"
    );
}
