//! End-to-end journey tests: multi-story flows through the real axum router and
//! a real Postgres schema (via the shared [`Harness`]), with a genuine session
//! token. Where the per-endpoint contract tests prove each route in isolation,
//! these prove that state produced by one story is correctly consumed by the
//! next — the actual operator workflows from quickstart.md, exercised as a chain.
//!
//! Each test skips cleanly if Postgres is unreachable (same gate as the contract
//! suite). Run: `cargo test -p iris-api --test e2e`.

#[path = "support.rs"]
mod support;

use serde_json::json;
use support::Harness;

/// US1 → US2 → US3: an operator signs in, builds an outbound configuration,
/// previews and applies the compiled KumoMTA policy, and sees the
/// reload-vs-restart semantics behave across successive applies.
#[tokio::test]
async fn operator_config_lifecycle_journey() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // US1: the bootstrapped session resolves to the owner. (`/auth/me` returns
    // the identity at the top level, not inside the list envelope.)
    let (status, me) = h.request("GET", "/api/v1/auth/me", Some(&t), None).await;
    assert_eq!(status, 200, "{me}");
    assert_eq!(me["email"], support::OWNER_EMAIL);
    assert!(
        me["roles"]
            .as_array()
            .map(|r| !r.is_empty())
            .unwrap_or(false),
        "owner has roles"
    );

    // US2: build an outbound config — egress IP, a group over it, a listener,
    // and a routing rule that pins traffic to the pool.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/vmtas",
            Some(&t),
            Some(json!({ "name": "vmta-1", "ip_address": "10.0.0.9", "ehlo_domain": "mail.example.com" })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let vmta_id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/vmta-groups",
            Some(&t),
            Some(json!({ "name": "pool-a", "members": [{ "vmta_id": vmta_id, "weight": 5 }] })),
        )
        .await;
    assert_eq!(status, 201);

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({ "name": "mx", "kind": "inbound-mx", "port": 25, "hostname": "mx.example.com" })),
        )
        .await;
    assert_eq!(status, 201);

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({ "priority": 10, "match_recipient": "example.com", "mailclass": "bulk", "egress_pool": "pool-a" })),
        )
        .await;
    assert_eq!(status, 201);

    // US2: preview the compiled policy — must lint clean and carry a checksum.
    let (status, preview) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(
        preview["valid"], true,
        "lint issues: {}",
        preview["lint_issues"]
    );
    let content = preview["content"].as_str().unwrap();
    assert!(
        content.contains("kumo.on('init'"),
        "policy has an init block"
    );
    assert!(
        content.contains("10.0.0.9"),
        "the egress IP reached the policy"
    );
    let checksum = preview["checksum"].as_str().unwrap().to_string();
    assert!(!checksum.is_empty());

    // Nothing applied yet → status reports drift.
    let (_, status_body) = h
        .request("GET", "/api/v1/kumo-config/status", Some(&t), None)
        .await;
    assert_eq!(status_body["data"]["drift"], true);

    // First apply introduces the init block → a restart (stub has the hook).
    let (status, applied) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{applied}");
    assert_eq!(applied["status"], "applied");
    assert_eq!(
        applied["restarted"], true,
        "new init block forces a restart"
    );

    // The applied config now matches what we previewed; drift clears.
    let (_, applied_doc) = h
        .request("GET", "/api/v1/kumo-config/applied", Some(&t), None)
        .await;
    assert_eq!(
        applied_doc["data"]["checksum"], checksum,
        "applied == previewed"
    );
    let (_, status_body) = h
        .request("GET", "/api/v1/kumo-config/status", Some(&t), None)
        .await;
    assert_eq!(status_body["data"]["drift"], false);

    // A non-init change (another VMTA) drifts but only needs a reload.
    h.request(
        "POST",
        "/api/v1/vmtas",
        Some(&t),
        Some(json!({ "name": "vmta-2", "ip_address": "10.0.0.10", "ehlo_domain": "mail.example.com" })),
    )
    .await;
    let (_, status_body) = h
        .request("GET", "/api/v1/kumo-config/status", Some(&t), None)
        .await;
    assert_eq!(status_body["data"]["drift"], true);
    assert_eq!(
        status_body["data"]["restart_required"], false,
        "vmta change reloads"
    );

    let (status, applied) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(applied["restarted"], false, "reload only, no restart");

    // US3: the privileged actions were audited along the way.
    let (status, audit) = h.request("GET", "/api/v1/audit", Some(&t), None).await;
    assert_eq!(status, 200);
    assert!(
        audit["data"]
            .as_array()
            .map(|a| !a.is_empty())
            .unwrap_or(false),
        "config applies produced audit entries"
    );
}

/// US4 → US8: an operator configures deliverability (DKIM + a suppression),
/// provisions a GreenArrow-compatible injection credential, and the injection
/// listener then authenticates, enforces the recipient cap, and honours a
/// later disable — all against the same stored credential.
#[tokio::test]
async fn deliverability_then_injection_journey() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // US4: a DKIM domain (key generated server-side — private key never returned).
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/dkim-domains",
            Some(&t),
            Some(json!({ "domain": "example.com", "selector": "s1" })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert!(
        !body.to_string().to_lowercase().contains("private"),
        "DKIM private key must not appear in the response"
    );

    // US4: suppress an address, confirm it is listed with an expiry, then lift it.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/suppressions",
            Some(&t),
            Some(json!({ "address": "blocked@example.com", "reason": "e2e", "ttl_secs": 3600 })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let supp_id = body["data"]["id"].as_str().unwrap().to_string();
    let (_, list) = h
        .request("GET", "/api/v1/suppressions", Some(&t), None)
        .await;
    assert_eq!(list["meta"]["total"], 1);
    assert!(
        list["data"][0]["expires_at"].is_string(),
        "TTL recorded as expiry"
    );
    let (status, _) = h
        .request(
            "DELETE",
            &format!("/api/v1/suppressions/{supp_id}"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 204);

    // US8: provision an injection credential capped at 2 recipients.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&t),
            Some(json!({ "name": "campaign", "username": "sender1", "password": "pw1", "max_recipients": 2 })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert!(
        !body.to_string().contains("pw1"),
        "injection password must not leak"
    );
    let cred_id = body["data"]["id"].as_str().unwrap().to_string();

    // The injection listener authenticates the credential (no session token).
    let (status, inj) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({ "username": "sender1", "password": "pw1", "message": "From: a@x.com\r\n\r\nhi", "recipients": ["a@x.com"] })),
        )
        .await;
    assert_eq!(status, 202, "{inj}");
    assert_eq!(inj["data"]["accepted"], true);

    // Wrong password is rejected.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({ "username": "sender1", "password": "nope", "recipients": ["a@x.com"] })),
        )
        .await;
    assert_eq!(status, 401);

    // Over the recipient cap is rejected.
    let (status, _) = h
        .request("POST", "/api/v1/inject", None, Some(json!({ "username": "sender1", "password": "pw1", "message": "From: a@x.com\r\n\r\nhi", "recipients": ["a@x.com", "b@x.com", "c@x.com"] })))
        .await;
    assert_eq!(status, 400);

    // Disabling the credential takes effect for the next injection.
    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/injection-credentials/{cred_id}/enabled"),
            Some(&t),
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({ "username": "sender1", "password": "pw1", "message": "From: a@x.com\r\n\r\nhi", "recipients": ["a@x.com"] })),
        )
        .await;
    assert_eq!(status, 401, "disabled credential no longer injects");
}

/// US5 → US6 → US7: inbound routing, an inbox-monitoring account + probe (with
/// the password-at-rest invariant), and operations (global settings round-trip,
/// retention policy + run, ACME issuance) — the back-office control surfaces.
#[tokio::test]
async fn inbound_monitoring_operations_journey() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // US5: an inbound route with rspamd scanning enforced.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/inbound-routes",
            Some(&t),
            Some(json!({ "domain": "mail.example.com", "kind": "webhook", "destination": "https://hook.example/in", "spam_scan": "enforce" })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let (_, routes) = h
        .request("GET", "/api/v1/inbound-routes", Some(&t), None)
        .await;
    assert_eq!(routes["data"].as_array().unwrap().len(), 1);

    // US6: a monitoring account — the mailbox password must never be echoed.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/monitoring/accounts",
            Some(&t),
            Some(json!({ "provider": "gmail", "protocol": "imap", "host": "imap.gmail.com", "port": 993, "username": "probe@example.com", "password": "super-secret" })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert!(
        !body.to_string().contains("super-secret"),
        "mailbox password leaked"
    );
    let account_id = body["data"]["id"].as_str().unwrap().to_string();

    // Verify via the stub fetcher, then launch a probe against the account.
    let (status, verify) = h
        .request(
            "POST",
            &format!("/api/v1/monitoring/accounts/{account_id}/verify"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200, "{verify}");
    assert_eq!(verify["data"]["verified"], true);

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/monitoring/probes",
            Some(&t),
            Some(json!({ "account_id": account_id })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let (_, probes) = h
        .request("GET", "/api/v1/monitoring/probes", Some(&t), None)
        .await;
    assert!(!probes["data"].as_array().unwrap().is_empty());

    // US7: global settings round-trip — a PUT is reflected by the next GET.
    let (status, _) = h
        .request(
            "PUT",
            "/api/v1/global-settings",
            Some(&t),
            Some(json!({ "bounce_domain": "bounce.example.com", "suppression_ttl_secs": 86400, "auto_suppress_hard_bounces": false, "soft_bounce_threshold": 3, "fbl_require_verification": false })),
        )
        .await;
    assert_eq!(status, 200);
    let (_, gs) = h
        .request("GET", "/api/v1/global-settings", Some(&t), None)
        .await;
    assert_eq!(
        gs["data"]["bounce_domain"], "bounce.example.com",
        "setting persisted"
    );

    // US7: a retention policy, then a manual run.
    let (status, _) = h
        .request(
            "PUT",
            "/api/v1/retention",
            Some(&t),
            Some(json!({ "table_name": "mail_records", "compress_after_days": 7, "drop_after_days": 90 })),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = h
        .request("POST", "/api/v1/retention/run", Some(&t), None)
        .await;
    assert_eq!(status, 200);

    // US7: a certificate request in a simulated setup says that it is simulated.
    let (status, cert) = h
        .request(
            "POST",
            "/api/v1/acme/certificates",
            Some(&t),
            Some(json!({ "domain": "mail.example.com" })),
        )
        .await;
    assert_eq!(status, 202, "{cert}");
    assert_eq!(cert["data"]["simulated"], true);

    // US7: the dashboard summary aggregates the state we just created.
    let (status, summary) = h
        .request("GET", "/api/v1/dashboard/summary", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{summary}");
    assert!(
        summary["data"].is_object(),
        "dashboard returns a summary object"
    );
}

/// Cross-cutting: an unauthenticated request to a protected route is refused,
/// and a bad bearer token is refused — the RBAC gate is server-side, not UI-only.
#[tokio::test]
async fn unauthenticated_access_is_refused_journey() {
    let Some(h) = Harness::setup().await else {
        return;
    };

    // No token at all.
    let (status, _) = h.request("GET", "/api/v1/users", None, None).await;
    assert_eq!(status, 401, "no token → unauthenticated");

    // A syntactically-present but invalid token.
    let (status, _) = h
        .request("GET", "/api/v1/users", Some("not-a-real-token"), None)
        .await;
    assert_eq!(status, 401, "garbage token → unauthenticated");

    // With a real owner token the same route succeeds.
    let t = h.owner_token().await;
    let (status, _) = h.request("GET", "/api/v1/users", Some(&t), None).await;
    assert_eq!(status, 200, "owner token → authorized");
}
