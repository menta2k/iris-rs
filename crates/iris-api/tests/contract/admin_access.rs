//! Admin access changes reach the real authentication and credential stores.
use crate::support::{Harness, OWNER_PASSWORD};
use serde_json::{json, Value};

const USERS: &str = "/api/v1/users";
const CHANGE: &str = "/api/v1/auth/password";
const INITIAL: &str = " temporary 🔑 ";
const NEXT: &str = " rotated 🔑🔑🔑 ";

async fn check_audit(h: &Harness, token: &str, expected: &[&str]) {
    for action in expected {
        h.assert_audit(token, action, true, &[INITIAL, NEXT, OWNER_PASSWORD])
            .await;
    }
}

#[tokio::test]
async fn user_access_changes_and_last_owner() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    let (_, me) = h.request("GET", "/api/v1/auth/me", t, None).await;
    let target = format!("{USERS}/{}", me["id"].as_str().unwrap());
    assert_eq!(
        h.request("PATCH", &target, t, Some(json!({"roles":["viewer"]})))
            .await
            .0,
        409
    );
    let email = "admin-test@example.org";
    let mut body = json!({"email":email,"password":"🔑".repeat(11),"roles":["viewer"]});
    assert_eq!(h.request("POST", USERS, t, Some(body.clone())).await.0, 400);
    body["password"] = json!(INITIAL);
    let (status, created) = h.request("POST", USERS, t, Some(body)).await;
    assert_eq!(status, 201);
    assert!(!created.to_string().contains(INITIAL));
    let target = format!("{USERS}/{}", created["data"]["id"].as_str().unwrap());
    let reset = format!("{target}/password");
    let iris_auth::LoginResult::Complete { token } = h.auth.login(email, INITIAL).await.unwrap()
    else {
        panic!("unexpected MFA")
    };
    let viewer = Some(token.as_str());
    let replace = Some(json!({"roles":["operator"]}));
    assert_eq!(
        h.request("PATCH", &target, viewer, replace.clone()).await.0,
        403
    );
    assert_eq!(
        h.request("PATCH", &target, t, Some(json!({"roles":["missing"]})))
            .await
            .0,
        400
    );
    assert_eq!(
        h.request("PATCH", &target, t, replace).await.1["data"]["roles"],
        json!(["operator"])
    );
    let mut change = json!({"current_password":"wrong","new_password":NEXT});
    assert_eq!(
        h.request("POST", CHANGE, viewer, Some(change.clone()))
            .await
            .0,
        401
    );
    change["current_password"] = json!(INITIAL);
    assert_eq!(
        h.request("POST", CHANGE, viewer, Some(change)).await.1["data"]["ok"],
        true
    );
    assert!(h.auth.login(email, INITIAL).await.is_err());
    assert!(h.auth.login(email, NEXT).await.is_ok());
    let new = Some(json!({"new_password":INITIAL}));
    assert_eq!(h.request("POST", &reset, viewer, new.clone()).await.0, 403);
    assert_eq!(
        h.request("POST", &reset, t, Some(json!({"new_password":"short"})))
            .await
            .0,
        400
    );
    assert_eq!(
        h.request("POST", &reset, t, new).await.1["data"]["ok"],
        true
    );
    assert!(h.auth.login(email, NEXT).await.is_err());
    assert!(h.auth.login(email, INITIAL).await.is_ok());
    check_audit(
        &h,
        &owner,
        &[
            "user.create",
            "user.update",
            "auth.password.change",
            "user.password_reset",
        ],
    )
    .await;
}

async fn check_storage(h: &Harness, table: &str, secret: &str) {
    let enc: String = sqlx::query_scalar(&format!("SELECT password FROM {table}"))
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert!(!enc.contains(secret));
    assert!(h.auth.cipher().decrypt_str(&enc).unwrap() == secret);
}

#[tokio::test]
async fn credentials_are_required_encrypted_and_write_only() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    let viewer = h.token_for_role("viewer").await;
    for (path, table, mut body) in [
        (
            "/api/v1/monitoring/accounts",
            "monitoring_accounts",
            json!({"provider":"test","host":"imap.example.org","username":"mail@example.org"}),
        ),
        (
            "/api/v1/injection-credentials",
            "injection_credentials",
            json!({"name":"test","username":"sender"}),
        ),
    ] {
        assert!(h
            .request("POST", path, t, Some(body.clone()))
            .await
            .0
            .is_client_error());
        body["password"] = json!(" \t ");
        assert_eq!(h.request("POST", path, t, Some(body.clone())).await.0, 400);
        body["password"] = json!(INITIAL);
        let (status, row) = h.request("POST", path, t, Some(body)).await;
        assert_eq!(status, 201);
        assert!(!row.to_string().contains(INITIAL));
        assert!(row["data"].get("password").is_none());
        let target = format!("{path}/{}", row["data"]["id"].as_str().unwrap());
        let rotate = format!("{target}/password");
        let body = Some(json!({"password":NEXT}));
        assert_eq!(
            h.request("PUT", &rotate, Some(&viewer), body.clone())
                .await
                .0,
            403
        );
        assert_eq!(
            h.request("PUT", &rotate, t, Some(json!({"password":" "})))
                .await
                .0,
            400
        );
        check_storage(&h, table, INITIAL).await;
        let (status, reply) = h.request("PUT", &rotate, t, body).await;
        assert_eq!(status, 204);
        assert_eq!(reply, Value::Null);
        check_storage(&h, table, NEXT).await;
        assert!(!h
            .request("GET", path, t, None)
            .await
            .1
            .to_string()
            .contains(NEXT));
        if table == "injection_credentials" {
            for enabled in [false, true] {
                let (status, row) = h
                    .request(
                        "PUT",
                        &format!("{target}/enabled"),
                        t,
                        Some(json!({"enabled":enabled})),
                    )
                    .await;
                assert_eq!(status, 200);
                assert_eq!(row["data"]["enabled"], enabled);
                check_storage(&h, table, NEXT).await;
            }
            assert_eq!(
                h.request("DELETE", &target, Some(&viewer), None).await.0,
                403
            );
            assert_eq!(h.request("DELETE", &target, t, None).await.0, 204);
            assert_eq!(h.request("DELETE", &target, t, None).await.0, 404);
        }
    }
    check_audit(
        &h,
        &owner,
        &[
            "monitoring_account.set_password",
            "injection_credential.set_password",
            "injection_credential.set_enabled",
            "injection_credential.delete",
        ],
    )
    .await;
}

#[tokio::test]
async fn navigation_does_not_change_api_permissions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let settings = h.token_with("settings:read").await;
    let mail = h.token_with("mail:read").await;
    for (path, allowed, denied) in [
        ("/api/v1/mail-records", &mail, &settings),
        ("/api/v1/global-settings", &settings, &mail),
    ] {
        let (status, reply) = h.request("GET", path, Some(allowed), None).await;
        assert_eq!(status, 200, "{path}");
        assert!(reply.get("data").is_some());
        let (status, reply) = h.request("GET", path, Some(denied), None).await;
        assert_eq!(status, 403, "{path}");
        assert!(reply.get("data").is_none());
    }
}

#[tokio::test]
async fn stale_navigation_targets_do_not_fall_back_to_other_records() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let alerts = h.token_with("alerts:read").await;
    let config = h.token_with("vmta:read").await;
    for (path, allowed, denied) in [
        ("/api/v1/alerts/incidents/999999", &alerts, &config),
        ("/api/v1/kumo-config/versions/999999", &config, &alerts),
    ] {
        for _ in 0..2 {
            let (status, reply) = h.request("GET", path, Some(allowed), None).await;
            assert_eq!(status, 404, "{path}");
            assert!(reply.get("data").is_none());
        }
        let (status, reply) = h.request("GET", path, Some(denied), None).await;
        assert_eq!(status, 403, "{path}");
        assert!(reply.get("data").is_none());
    }
}
