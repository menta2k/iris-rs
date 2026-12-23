//! T098 — contract tests for the operations domain (US7).

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn dashboard_and_queues() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request("GET", "/api/v1/dashboard/summary", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["data"]["total_messages"].is_number());

    // Rich stats read model: all aggregate arrays present + the size average.
    let (status, body) = h
        .request("GET", "/api/v1/dashboard/stats", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    for key in [
        "by_type",
        "top_domains",
        "by_vmta",
        "by_classification",
        "volume",
        "size_histogram",
    ] {
        assert!(
            body["data"][key].is_array(),
            "stats.{key} should be an array"
        );
    }
    assert!(body["data"]["avg_size_bytes"].is_number());

    let (status, body) = h.request("GET", "/api/v1/queues", Some(&t), None).await;
    assert_eq!(status, 200);
    assert!(body["data"].is_array());

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/queues/action",
            Some(&t),
            Some(json!({
                "action": "suspend", "queue": "default"
            })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["data"]["summary"]
        .as_str()
        .unwrap()
        .contains("default"));
}

#[tokio::test]
async fn global_settings_roundtrip() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, _) = h
        .request("GET", "/api/v1/global-settings", Some(&t), None)
        .await;
    assert_eq!(status, 200);

    let (status, body) = h
        .request(
            "PUT",
            "/api/v1/global-settings",
            Some(&t),
            Some(json!({
                "bounce_domain": "bounce.example.com", "suppression_ttl_secs": 86400,
                "auto_suppress_hard_bounces": false, "soft_bounce_threshold": 3,
                "fbl_require_verification": false
            })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["bounce_domain"], "bounce.example.com");
    assert_eq!(body["data"]["soft_bounce_threshold"], 3);
}

#[tokio::test]
async fn classifications_and_event_processors() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/subject-classifications",
            Some(&t),
            Some(json!({
                "name": "promo", "pattern": "sale", "label": "promotional"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");

    // Invalid event-processor driver rejected.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/event-processors",
            Some(&t),
            Some(json!({
                "name": "bad", "driver": "ftp"
            })),
        )
        .await;
    assert_eq!(status, 400);

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/event-processors",
            Some(&t),
            Some(json!({
                "name": "fbl-hook", "driver": "webhook", "endpoint": "https://hook.example/e"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request(
            "POST",
            &format!("/api/v1/event-processors/{id}/test"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["tested"], true);
}

#[tokio::test]
async fn retention_acme_monitor_and_tools() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request(
            "PUT",
            "/api/v1/retention",
            Some(&t),
            Some(json!({
                "table_name": "mail_records", "compress_after_days": 7, "drop_after_days": 90
            })),
        )
        .await;
    assert_eq!(status, 200, "{body}");

    let (status, _) = h
        .request("POST", "/api/v1/retention/run", Some(&t), None)
        .await;
    assert_eq!(status, 200);

    // ACME request issues a cert (stub self-signed) → active + expiry.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/acme/certificates",
            Some(&t),
            Some(json!({
                "domain": "mail.example.com"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["data"]["status"], "active");
    assert!(body["data"]["expires_at"].is_string());

    // System monitor test sends via the stub notifier.
    let (status, _) = h
        .request(
            "PUT",
            "/api/v1/system-monitor",
            Some(&t),
            Some(json!({
                "enabled": true, "notify_email": "ops@example.com"
            })),
        )
        .await;
    assert_eq!(status, 200);
    let (status, body) = h
        .request("POST", "/api/v1/system-monitor/test", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["data"]["summary"]
        .as_str()
        .unwrap()
        .contains("ops@example.com"));

    // Tools.
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/tools/diagnose",
            Some(&t),
            Some(json!({
                "sender": "news@example.com"
            })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["domain"], "example.com");

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/tools/rbl-check",
            Some(&t),
            Some(json!({
                "ip": "203.0.113.5"
            })),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/tools/rbl-check",
            Some(&t),
            Some(json!({
                "ip": "not-an-ip"
            })),
        )
        .await;
    assert_eq!(status, 400);
}
