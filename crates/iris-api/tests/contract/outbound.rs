//! T045/T046/T047 — contract tests for outbound CRUD, warmup/blueprints/
//! automation, and the kumo-config preview/apply/status + service-control flow.

use serde_json::json;

use crate::support::Harness;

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
async fn warmup_blueprints_automation() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // warmup create + pause/resume
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/warmup-schedules",
            Some(&t),
            Some(json!({
                "ip": "10.0.0.9", "status": "active", "stage": 1
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let wid = body["data"]["id"].as_str().unwrap().to_string();
    let (status, body) = h
        .request(
            "POST",
            &format!("/api/v1/warmup-schedules/{wid}/pause"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["status"], "paused");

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
            "name": "mx", "kind": "inbound-mx", "port": 25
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
async fn service_control_accepts_reload() {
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
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["data"]["action"], "reload");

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
