//! T098 — contract tests for the operations domain (US7).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

use iris_api::{AddressLookup, Blocklists};
use iris_core::{DomainError, DomainResult, RenderedPolicy};
use iris_mta::{ApplyOutcome, MtaAdapter, MtaCommand};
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
    assert_eq!(status, 409, "{body}");
    assert!(body.to_string().contains("not connected"), "{body}");
}

#[tokio::test]
async fn retention_monitor_and_tools() {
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
}

struct FakeMta(DomainResult<String>);

#[async_trait::async_trait]
impl MtaAdapter for FakeMta {
    async fn apply_config(&self, _: &RenderedPolicy, _: bool) -> DomainResult<ApplyOutcome> {
        Err(DomainError::internal("unused"))
    }
    async fn execute(&self, _: MtaCommand) -> DomainResult<String> {
        self.0.clone()
    }
}

#[tokio::test]
async fn service_control_reports_what_happened() {
    for (result, expected) in [
        (Ok("reload hook ok".to_string()), 200),
        (Err(DomainError::dependency("hook exited 3: broken")), 502),
        (
            Err(DomainError::conflict("no reload hook is configured")),
            409,
        ),
    ] {
        let Some(h) = Harness::setup_with(|s| {
            s.mta = Arc::new(FakeMta(result.clone()));
            s.integrations.mail_server_simulated = false;
        })
        .await
        else {
            return;
        };
        let t = h.owner_token().await;
        let request = Some(json!({ "action": "reload" }));
        let (status, body) = h
            .request("POST", "/api/v1/service-control", Some(&t), request.clone())
            .await;
        assert_eq!(status, expected, "{body}");
        match result {
            Ok(summary) => assert_eq!(
                body["data"],
                json!({ "status": "done", "action": "reload", "node_id": "iris-test",
                    "summary": summary })
            ),
            Err(e) => assert!(body.to_string().contains(&e.message), "{body}"),
        }
        // The audit log has the outcome too.
        let (_, audit) = h.request("GET", "/api/v1/audit", Some(&t), None).await;
        let entry = audit["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["action"] == "service.reload")
            .expect("audited")
            .clone();
        assert_eq!(entry["success"], expected == 200, "{entry}");

        let viewer = h.token_for_role("viewer").await;
        let (status, _) = h
            .request("POST", "/api/v1/service-control", Some(&viewer), request)
            .await;
        assert_eq!(status, 403);
    }
}

/// Knows the names it is given; anything else is not listed.
struct FakeDns(HashMap<String, DomainResult<Vec<IpAddr>>>);

#[async_trait::async_trait]
impl AddressLookup for FakeDns {
    async fn addresses(&self, name: &str) -> DomainResult<Vec<IpAddr>> {
        self.0.get(name).cloned().unwrap_or_else(|| Ok(vec![]))
    }
}

#[tokio::test]
async fn blocklists_are_really_asked() {
    let v6 = format!("1.{}8.b.d.0.1.0.0.2", "0.".repeat(23));
    let failed = Err(DomainError::dependency("timed out"));
    let answers = HashMap::from([
        (
            "2.0.0.127.one.test".into(),
            Ok(vec!["127.0.0.4".parse().unwrap()]),
        ),
        ("2.0.0.127.two.test".into(), failed.clone()),
        ("3.0.0.127.two.test".into(), failed),
        // The list refuses to answer this resolver, which is not a listing.
        (
            "4.0.0.127.one.test".into(),
            Ok(vec!["127.255.255.254".parse().unwrap()]),
        ),
        // A provider that redirects unknown names.
        (
            "5.0.0.127.one.test".into(),
            Ok(vec!["203.0.113.9".parse().unwrap()]),
        ),
        (
            format!("{v6}.one.test"),
            Ok(vec!["127.0.0.2".parse().unwrap()]),
        ),
    ]);
    let zones = vec!["one.test".to_string(), "two.test".to_string()];
    let lists = Arc::new(Blocklists::new(zones, Arc::new(FakeDns(answers))));
    let Some(h) = Harness::setup_with(|s| s.blocklists = lists).await else {
        return;
    };
    let t = h.owner_token().await;
    for (ip, listed, one, two) in [
        ("127.0.0.2", json!(true), "listed", "unknown"),
        ("127.0.0.3", json!(null), "not_listed", "unknown"),
        ("127.0.0.4", json!(null), "unknown", "not_listed"),
        ("127.0.0.5", json!(null), "unknown", "not_listed"),
        ("127.0.0.6", json!(false), "not_listed", "not_listed"),
        ("2001:db8::1", json!(true), "listed", "not_listed"),
    ] {
        let (status, body) = h
            .request(
                "POST",
                "/api/v1/tools/rbl-check",
                Some(&t),
                Some(json!({ "ip": ip })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let data = &body["data"];
        assert_eq!(data["listed"], listed, "{ip}: {body}");
        assert_eq!(data["lists"][0]["zone"], "one.test");
        assert_eq!(data["lists"][0]["result"], one, "{ip}: {body}");
        assert_eq!(data["lists"][1]["result"], two, "{ip}: {body}");
    }
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/tools/rbl-check",
            Some(&t),
            Some(json!({ "ip": "no" })),
        )
        .await;
    assert_eq!(status, 400);
}
