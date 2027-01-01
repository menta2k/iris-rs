//! T045/T046/T047 — contract tests for outbound CRUD, blueprints/
//! automation, and the kumo-config preview/apply/status + service-control flow.

use serde_json::json;

use crate::support::Harness;

async fn add_vmta(h: &Harness, name: &str) {
    let sql = format!(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ('{name}', '192.0.2.9', 'x.test')"
    );
    h.exec(&sql).await;
}

#[tokio::test]
async fn vmta_and_group_crud() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // create VMTA
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/vmtas",
            Some(&t),
            Some(json!({
                "name": "vmta-1", "ip_address": "10.0.0.9", "ehlo_domain": "mail.example.com"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let vmta_id = body["data"]["id"].as_str().unwrap().to_string();

    // list
    let (status, body) = h.request("GET", "/api/v1/vmtas", Some(&t), None).await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    // create group with that member
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/vmta-groups",
            Some(&t),
            Some(json!({
                "name": "pool-a", "members": [{ "vmta_id": vmta_id, "weight": 5 }]
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["members"][0]["weight"], 5);
}

#[tokio::test]
async fn routing_rules_require_routing_permission() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    add_vmta(&h, "pool-a").await;
    let (status, body) = h.request("POST", "/api/v1/routing-rules", Some(&t), Some(json!({
        "priority": 10, "match_recipient": "example.com", "mailclass": "bulk", "egress_pool": "pool-a"
    }))).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["mailclass"], "bulk");

    let (status, _) = h
        .request("GET", "/api/v1/routing-rules", Some(&t), None)
        .await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn a_rule_needs_a_target_that_exists() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    add_vmta(&h, "v1").await;
    let body = |target: &str, enabled: bool| {
        Some(json!({ "match_recipient": "x.test", "egress_pool": target, "enabled": enabled }))
    };
    let path = "/api/v1/routing-rules";
    let (status, told) = h.request("POST", path, Some(&t), body("typo", true)).await;
    assert_eq!(status, 400);
    assert!(told.to_string().contains("'typo'"), "{told}");
    let (status, _) = h
        .request("POST", path, Some(&t), body("later", false))
        .await;
    assert_eq!(status, 201, "a disabled rule sends nothing");
    let (status, made) = h.request("POST", path, Some(&t), body(" v1 ", true)).await;
    assert_eq!(
        (status.as_u16(), &made["data"]["egress_pool"]),
        (201, &json!("v1"))
    );
    let one = format!("{path}/{}", made["data"]["id"].as_str().unwrap());
    let (status, _) = h.request("PATCH", &one, Some(&t), body("typo", true)).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn blueprints_automation() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // blueprint seed is idempotent
    let (status, body) = h
        .request("POST", "/api/v1/blueprints/seed", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["created"], 2);
    let (status, body) = h
        .request("POST", "/api/v1/blueprints/seed", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["created"], 0, "second seed is a no-op");

    // automation rule
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/automation-rules",
            Some(&t),
            Some(json!({
                "name": "throttle-gmail", "rule": { "domain": "gmail.com", "max": 100 }
            })),
        )
        .await;
    assert_eq!(status, 201);
}

#[tokio::test]
async fn preview_apply_status_flow() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Seed some config so the policy is non-trivial.
    h.request(
        "POST",
        "/api/v1/vmtas",
        Some(&t),
        Some(json!({
            "name": "vmta-1", "ip_address": "10.0.0.9", "ehlo_domain": "mail.example.com"
        })),
    )
    .await;
    h.request(
        "POST",
        "/api/v1/listeners",
        Some(&t),
        Some(json!({
            "name": "mx", "kind": "inbound-mx", "port": 25, "hostname": "mx.example.com"
        })),
    )
    .await;

    // preview → valid, has a checksum
    let (status, body) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["valid"], true, "lint issues: {}", body["lint_issues"]);
    assert!(body["content"].as_str().unwrap().contains("kumo.on('init'"));
    let preview_checksum = body["checksum"].as_str().unwrap().to_string();
    assert!(!preview_checksum.is_empty());

    // status before apply → drift (nothing applied yet)
    let (_, body) = h
        .request("GET", "/api/v1/kumo-config/status", Some(&t), None)
        .await;
    assert_eq!(body["data"]["drift"], true);

    // apply → first apply forces a restart (init block is new); stub has a hook
    let (status, body) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "applied");
    assert_eq!(
        body["restarted"], true,
        "first apply (new init block) restarts"
    );
    assert_eq!(body["manual_restart_required"], false);

    // applied reflects the checksum; status shows no drift
    let (_, body) = h
        .request("GET", "/api/v1/kumo-config/applied", Some(&t), None)
        .await;
    assert_eq!(body["data"]["checksum"], preview_checksum);
    let (_, body) = h
        .request("GET", "/api/v1/kumo-config/status", Some(&t), None)
        .await;
    assert_eq!(body["data"]["drift"], false, "no drift right after apply");
    assert_eq!(body["data"]["restart_required"], false);

    // A VMTA-only change → drift again but reload (no restart_required)
    h.request(
        "POST",
        "/api/v1/vmtas",
        Some(&t),
        Some(json!({
            "name": "vmta-2", "ip_address": "10.0.0.10", "ehlo_domain": "mail.example.com"
        })),
    )
    .await;
    let (_, body) = h
        .request("GET", "/api/v1/kumo-config/status", Some(&t), None)
        .await;
    assert_eq!(body["data"]["drift"], true);
    assert_eq!(
        body["data"]["restart_required"], false,
        "vmta change reloads, not restarts"
    );

    let (status, body) = h
        .request("POST", "/api/v1/kumo-config/apply", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["restarted"], false,
        "reload only for a non-init change"
    );
}

#[tokio::test]
async fn service_control_in_a_simulated_setup() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/service-control",
            Some(&t),
            Some(json!({ "action": "reload" })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["status"], "done");
    assert_eq!(body["data"]["simulated"], true);

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/service-control",
            Some(&t),
            Some(json!({ "action": "bogus" })),
        )
        .await;
    assert_eq!(status, 400, "unknown action rejected");
}

#[tokio::test]
async fn listener_create_full_fields_and_validation() {
    // Parity with the original iris listener model: hostname + TLS cert/key +
    // require_auth + max_message_size round-trip, and the new validation rules.
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Full submission listener with TLS + auth + size round-trips every field.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({
                "name": "submission-tls",
                "kind": "submission",
                "bind": "0.0.0.0",
                "port": 587,
                "hostname": "smtp.example.com",
                "relay_allowlist": ["10.0.0.0/8"],
                "tls_enabled": true,
                "tls_cert_path": "/opt/kumomta/etc/tls/smtp.pem",
                "tls_key_path": "/opt/kumomta/etc/tls/smtp.key",
                "require_auth": true,
                "max_message_size": 52428800
            })),
        )
        .await;
    assert_eq!(status, 201, "full listener should be accepted: {body}");
    let d = &body["data"];
    assert_eq!(d["hostname"], "smtp.example.com");
    assert_eq!(d["tls_enabled"], true);
    assert_eq!(d["tls_cert_path"], "/opt/kumomta/etc/tls/smtp.pem");
    assert_eq!(d["require_auth"], true);
    assert_eq!(d["max_message_size"], 52_428_800);

    // Missing hostname → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({ "name": "no-host", "kind": "submission", "port": 2525 })),
        )
        .await;
    assert_eq!(status, 400, "hostname is required");

    // TLS enabled but no cert/key → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({
                "name": "tls-no-paths", "kind": "submission", "port": 2526,
                "hostname": "x.example.com", "tls_enabled": true
            })),
        )
        .await;
    assert_eq!(status, 400, "tls cert/key required when TLS enabled");

    // inbound-mx may not list relay hosts → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({
                "name": "mx-relay", "kind": "inbound-mx", "port": 2527,
                "hostname": "mx.example.com", "relay_allowlist": ["10.0.0.0/8"]
            })),
        )
        .await;
    assert_eq!(status, 400, "inbound-mx must not list relay hosts");
}

#[tokio::test]
async fn listener_allowed_from_domains_validation() {
    // Spec 007 (US2): a submission listener accepts a list of allowed From: domains
    // (stored lowercase); malformed entries and a non-empty list on an inbound-mx
    // listener are rejected; omitting the field yields [].
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // (a) submission listener with a valid (mixed-case) list → 201, lowercased.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({
                "name": "sub-af", "kind": "submission", "port": 587,
                "hostname": "smtp.example.com",
                "allowed_from_domains": ["Example.COM", "example.net"]
            })),
        )
        .await;
    assert_eq!(status, 201, "valid allowed_from accepted: {body}");
    let got = body["data"]["allowed_from_domains"].as_array().unwrap();
    let got: Vec<&str> = got.iter().map(|v| v.as_str().unwrap()).collect();
    assert!(
        got.contains(&"example.com") && got.contains(&"example.net"),
        "lowercased: {got:?}"
    );

    // (b) malformed entries → 400, nothing persisted.
    for bad in [
        json!(["cars .bg"]),
        json!(["no-reply@example.com"]),
        json!([""]),
        json!(["cars"]),
    ] {
        let (status, _) = h
            .request(
                "POST",
                "/api/v1/listeners",
                Some(&t),
                Some(json!({
                    "name": "sub-bad", "kind": "submission", "port": 2600,
                    "hostname": "smtp.example.com", "allowed_from_domains": bad
                })),
            )
            .await;
        assert_eq!(status, 400, "malformed allowed_from rejected: {bad:?}");
    }

    // (c) non-empty list on an inbound-mx listener → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({
                "name": "mx-af", "kind": "inbound-mx", "port": 2601,
                "hostname": "mx.example.com", "allowed_from_domains": ["example.com"]
            })),
        )
        .await;
    assert_eq!(
        status, 400,
        "allowed_from only valid on submission listeners"
    );

    // (d) omitting the field → [].
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/listeners",
            Some(&t),
            Some(json!({
                "name": "sub-none", "kind": "submission", "port": 2602,
                "hostname": "smtp.example.com"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(
        body["data"]["allowed_from_domains"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[tokio::test]
async fn routing_match_types_and_validation() {
    // Parity: route by recipient domain, recipient email, sender IP, or header —
    // each needs its own match field, and egress_pool is always required.
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    add_vmta(&h, "vip").await;
    add_vmta(&h, "ip-pool").await;

    // A recipient_email rule round-trips its match_type + value.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({
                "priority": 10, "match_type": "recipient_email",
                "match_recipient": "vip@example.com", "egress_pool": "vip"
            })),
        )
        .await;
    assert_eq!(
        status, 201,
        "recipient_email rule should be accepted: {body}"
    );
    assert_eq!(body["data"]["match_type"], "recipient_email");
    assert_eq!(body["data"]["match_recipient"], "vip@example.com");

    // A sender_ip rule.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({
                "match_type": "sender_ip", "match_sender_ip": "203.0.113.7", "egress_pool": "ip-pool"
            })),
        )
        .await;
    assert_eq!(status, 201, "sender_ip rule should be accepted");

    // recipient_email without a recipient value → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({ "match_type": "recipient_email", "egress_pool": "x" })),
        )
        .await;
    assert_eq!(status, 400, "recipient match requires match_recipient");

    // Any rule without an egress_pool → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({ "match_type": "recipient_domain", "match_recipient": "example.com" })),
        )
        .await;
    assert_eq!(status, 400, "egress_pool is required");
}

#[tokio::test]
async fn vmta_tls_mode_validation() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // A valid non-default TLS mode round-trips.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/vmtas",
            Some(&t),
            Some(json!({
                "name": "v-req", "ip_address": "10.0.0.5",
                "ehlo_domain": "mail.example.com", "tls_mode": "required"
            })),
        )
        .await;
    assert_eq!(status, 201, "valid tls_mode should be accepted: {body}");
    assert_eq!(body["data"]["tls_mode"], "required");

    // An unknown TLS mode is rejected at the boundary.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/vmtas",
            Some(&t),
            Some(json!({
                "name": "v-bad", "ip_address": "10.0.0.6",
                "ehlo_domain": "mail.example.com", "tls_mode": "sometimes"
            })),
        )
        .await;
    assert_eq!(status, 400, "unknown tls_mode must be rejected");
}

#[tokio::test]
async fn mailclass_rule_accepts_chained_conditions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    add_vmta(&h, "promo").await;

    // A mailclass rule with an OR-list of conditions round-trips.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({
                "match_type": "mailclass",
                "match_conditions": {"any": [
                    {"header": "X-Mail-Class", "value": "bulk"},
                    {"header": "X-Campaign", "value": "newsletter"}
                ]},
                "egress_pool": "promo"
            })),
        )
        .await;
    assert_eq!(status, 201, "chained conditions should be accepted: {body}");
    assert_eq!(
        body["data"]["match_conditions"]["any"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    // A mailclass rule with neither a header nor any condition → 400.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/routing-rules",
            Some(&t),
            Some(json!({ "match_type": "mailclass", "egress_pool": "x" })),
        )
        .await;
    assert_eq!(
        status, 400,
        "a mailclass match needs a header or a condition"
    );
}

/// KumoMTA takes one address. A mask would make it refuse every group of the VMTA.
#[tokio::test]
async fn vmta_address_must_be_one_ip_address() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let vmta = |name: &str, ip: &str| json!({ "name": name, "ip_address": ip, "ehlo_domain": "mail.example.com" });
    for bad in ["203.0.113.5/25", "203.0.113.5:25", "mx.example.com", ""] {
        let (status, body) = h
            .request("POST", "/api/v1/vmtas", Some(&t), Some(vmta("bad", bad)))
            .await;
        assert_eq!(status, 400, "{bad}: {body}");
        assert!(body.to_string().contains("single IP address"), "{body}");
    }
    // Blanks around it are dropped, and IPv6 is fine.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/vmtas",
            Some(&t),
            Some(vmta("v4", " 203.0.113.5 ")),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["ip_address"], "203.0.113.5");
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/vmtas",
            Some(&t),
            Some(vmta("v6", "2001:db8::5")),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    // A change cannot bring a mask in either.
    let id = body["data"]["id"].as_str().unwrap();
    let (status, body) = h
        .request(
            "PATCH",
            &format!("/api/v1/vmtas/{id}"),
            Some(&t),
            Some(vmta("v6", "2001:db8::5/64")),
        )
        .await;
    assert_eq!(status, 400, "{body}");
}
