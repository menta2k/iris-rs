//! Spec 025: API keys act as their user, as the user is now.

use serde_json::{json, Value};

use crate::support::{Harness, OWNER_EMAIL, OWNER_PASSWORD};

const KEYS: &str = "/auth/api-keys";

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = (!body.is_null()).then_some(body);
    let (status, body) = h
        .request(method, &format!("/api/v1{path}"), Some(t), body)
        .await;
    (status.as_u16(), body)
}

/// The value and the id of a new key.
async fn make(h: &Harness, t: &str, name: &str) -> (String, String) {
    let (status, body) = call(h, t, "POST", KEYS, json!({ "name": name })).await;
    assert_eq!(status, 201, "{body}");
    let text = |f: &str| body["data"][f].as_str().unwrap().to_string();
    (text("key"), text("id"))
}

async fn get(h: &Harness, t: &str, path: &str) -> u16 {
    call(h, t, "GET", path, Value::Null).await.0
}

#[tokio::test]
async fn a_key_has_the_permissions_that_its_user_has_now() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let session = h.token_for_role("viewer").await;
    let (key, _) = make(&h, &session, "ci").await;
    let me = |t: String| {
        let h = &h;
        async move { call(h, &t, "GET", "/auth/me", Value::Null).await.1 }
    };
    assert_eq!(me(key.clone()).await, me(session.clone()).await);
    assert_eq!(get(&h, &key, "/vmtas").await, 200);
    let vmta = json!({ "name": "v", "ip_address": "192.0.2.1", "ehlo_domain": "v.test" });
    assert_eq!(call(&h, &key, "POST", "/vmtas", vmta.clone()).await.0, 403);

    h.exec(
        "INSERT INTO user_roles SELECT u.id, r.id FROM users u, roles r
         WHERE u.email = 'viewer@example.com' AND r.name = 'operator'",
    )
    .await;
    assert_eq!(call(&h, &key, "POST", "/vmtas", vmta).await.0, 201);
    h.exec("DELETE FROM user_roles WHERE user_id = (SELECT id FROM users WHERE email = 'viewer@example.com')")
        .await;
    assert_eq!(get(&h, &key, "/vmtas").await, 403);

    h.exec("UPDATE users SET enabled = false WHERE email = 'viewer@example.com'")
        .await;
    assert_eq!(get(&h, &key, "/auth/me").await, 401);
    let more = call(&h, &session, "POST", KEYS, json!({ "name": "later" })).await;
    assert_eq!(more.0, 401, "a session from before");
    h.exec("UPDATE users SET enabled = true").await;
    assert_eq!(get(&h, &key, "/auth/me").await, 200);
}

#[tokio::test]
async fn revoked_expired_and_unknown_keys_are_refused_alike() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let ((a, id), (b, _)) = (make(&h, &t, "a").await, make(&h, &t, "b").await);
    let one = format!("{KEYS}/{id}");
    assert_eq!(call(&h, &t, "DELETE", &one, Value::Null).await.0, 204);
    assert_eq!(call(&h, &t, "DELETE", &one, Value::Null).await.0, 404);
    assert_eq!(get(&h, &b, "/auth/me").await, 200, "the other one works");
    h.exec("UPDATE api_keys SET expires_at = now() WHERE name = 'b'")
        .await;
    let changed = format!("{}x", &b[..b.len() - 1]);
    let mut answers = vec![];
    for key in [a.as_str(), b.as_str(), changed.as_str(), "iris_"] {
        answers.push(call(&h, key, "GET", "/auth/me", Value::Null).await);
    }
    assert!(answers.iter().all(|x| x.0 == 401 && *x == answers[0]));
    let (_, list) = call(&h, &t, "GET", KEYS, Value::Null).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["expired"], true);
    assert!(list["data"][0]["last_used_at"].is_string(), "{list}");
}

#[tokio::test]
async fn a_key_is_shown_once_and_kept_as_a_hash() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (key, _) = make(&h, &t, "  ci  ").await;
    let (_, list) = call(&h, &t, "GET", KEYS, Value::Null).await;
    assert_eq!(list["data"][0]["name"], "ci");
    assert_eq!(list["data"][0]["hint"], key[..9]);
    assert!(!list.to_string().contains(&key));
    let row: String = sqlx::query_scalar("SELECT k::text FROM api_keys k")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert!(!row.contains(&key[9..]));
    h.assert_audit(&t, "api_key.create", true, &[&key]).await;

    let name = |n: &str| json!({ "name": n });
    for (body, want) in [
        (name("ci"), 409),
        (name(" "), 400),
        (json!({ "name": "x", "expires_in_days": 0 }), 400),
        (json!({ "name": "x", "expires_in_days": 90 }), 201),
    ] {
        assert_eq!(
            call(&h, &t, "POST", KEYS, body.clone()).await.0,
            want,
            "{body}"
        );
    }
    h.exec(
        "INSERT INTO api_keys (user_id, name, hint, key_hash)
         SELECT id, 'n' || n, '', sha256(n::text::bytea) FROM users, generate_series(1, 18) n",
    )
    .await;
    let (status, told) = call(&h, &t, "POST", KEYS, name("one more")).await;
    assert_eq!(status, 400, "{told}");
}

#[tokio::test]
async fn a_key_cannot_take_over_the_account() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (key, id) = make(&h, &t, "leaked").await;
    let (_, me) = call(&h, &t, "GET", "/auth/me", Value::Null).await;
    let user = format!("/users/{}", me["id"].as_str().unwrap());
    let (reset, keys) = (format!("{user}/password"), format!("{user}/api-keys"));
    let new = "a new password 1";
    let change = json!({ "current_password": OWNER_PASSWORD, "new_password": new });
    for (method, path, body) in [
        ("GET", KEYS, Value::Null),
        ("POST", KEYS, json!({ "name": "more" })),
        ("DELETE", &format!("{KEYS}/{id}"), Value::Null),
        ("POST", "/auth/password", change),
        ("POST", "/auth/mfa/enroll", json!({})),
        ("POST", "/auth/mfa/confirm", json!({ "code": "000000" })),
        ("POST", "/auth/mfa/disable", json!({ "code": "000000" })),
        ("GET", &keys, Value::Null),
        ("DELETE", &format!("{keys}/{id}"), Value::Null),
        ("POST", &reset, json!({ "new_password": new })),
    ] {
        let (status, told) = call(&h, &key, method, path, body).await;
        assert_eq!(status, 403, "{method} {path}: {told}");
    }
    assert!(h.auth.login(OWNER_EMAIL, OWNER_PASSWORD).await.is_ok());
}

/// With the password alone one could enroll MFA anew, and so avoid it.
#[tokio::test]
async fn a_login_without_its_code_can_do_nothing() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec("UPDATE users SET mfa_secret = 'x', mfa_enrolled = true, mfa_confirmed = true")
        .await;
    let step = match h.auth.login(OWNER_EMAIL, OWNER_PASSWORD).await.unwrap() {
        iris_auth::LoginResult::MfaRequired { mfa_token } => mfa_token,
        iris_auth::LoginResult::Complete { .. } => unreachable!(),
    };
    for (method, path, body) in [
        ("GET", "/auth/me", Value::Null),
        ("POST", "/auth/mfa/enroll", json!({})),
        ("POST", KEYS, json!({ "name": "x" })),
    ] {
        assert_eq!(call(&h, &step, method, path, body).await.0, 401, "{path}");
    }
    assert_eq!(get(&h, &t, "/auth/me").await, 200);
    let (key, _) = make(&h, &t, "script").await;
    assert_eq!(get(&h, &key, "/auth/me").await, 200, "no code for a key");
}

#[tokio::test]
async fn who_manages_users_can_revoke_but_not_for_owners() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let viewer = h.token_for_role("viewer").await;
    let manager = h.token_with("user:write").await;
    let ids: Vec<(String, String)> =
        sqlx::query_as("SELECT email, id::text FROM users ORDER BY email")
            .fetch_all(h.db.pool())
            .await
            .unwrap();
    let keys_of = |email: &str| {
        let id = &ids.iter().find(|x| x.0 == email).unwrap().1;
        format!("/users/{id}/api-keys")
    };
    let (theirs, own) = (keys_of("viewer@example.com"), keys_of(OWNER_EMAIL));
    let (key, id) = make(&h, &viewer, "v").await;
    let (_, owner_key) = make(&h, &owner, "o").await;
    let other = h.token_with("mail:read").await;
    assert_eq!(get(&h, &other, &own).await, 403);
    assert_eq!(get(&h, &owner, &theirs).await, 200);
    let revoke = |t: String, path: String| {
        let h = &h;
        async move { call(h, &t, "DELETE", &path, Value::Null).await.0 }
    };
    let path = format!("{own}/{owner_key}");
    assert_eq!(revoke(manager.clone(), path).await, 403);
    let wrong_user = format!("{own}/{id}");
    assert_eq!(revoke(owner.clone(), wrong_user).await, 404);
    assert_eq!(revoke(viewer.clone(), format!("{theirs}/{id}")).await, 403);
    assert_eq!(revoke(manager, format!("{theirs}/{id}")).await, 204);
    assert_eq!(get(&h, &key, "/auth/me").await, 401);
}

#[tokio::test]
async fn the_audit_log_names_the_key() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (key, id) = make(&h, &t, "deploy").await;
    let vmta = |n: &str| json!({ "name": n, "ip_address": "192.0.2.1", "ehlo_domain": "v.test" });
    assert_eq!(call(&h, &key, "POST", "/vmtas", vmta("a")).await.0, 201);
    let applied = call(&h, &key, "POST", "/kumo-config/apply", json!({})).await;
    assert_eq!(applied.0, 200, "{}", applied.1);
    assert_eq!(call(&h, &t, "POST", "/vmtas", vmta("b")).await.0, 201);
    assert_eq!(
        call(&h, &t, "POST", "/retention/confirm", Value::Null)
            .await
            .0,
        204
    );
    let ran = call(&h, &key, "POST", "/retention/run", Value::Null).await;
    assert_eq!(ran.0, 200, "{}", ran.1);
    // As it is shown: fields that look like secrets are left out there.
    let (_, log) = call(&h, &t, "GET", "/audit?page_size=100", Value::Null).await;
    let entries = log["data"].as_array().unwrap();
    let of = |action: &str| -> Vec<Value> {
        let has = |e: &&Value| e["action"].as_str().unwrap().contains(action);
        let found = entries.iter().filter(has);
        found.map(|e| e["detail"]["via_key"].clone()).collect()
    };
    let named = json!({ "id": id, "name": "deploy" });
    let vmtas = of("vmta");
    assert_eq!(vmtas.len(), 2, "{entries:#?}");
    assert!(vmtas.contains(&named) && vmtas.contains(&Value::Null));
    for action in ["apply", "retention.run"] {
        assert!(of(action).contains(&named), "{action}: {entries:#?}");
    }
}
