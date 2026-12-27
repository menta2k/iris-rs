//! Spec 020. Persisted monitor settings, test delivery and evidence.
use crate::support::{limited_session, Harness};
use iris_core::{Destination, DomainError, DomainResult, Notification, Notifier};
use serde_json::{json, Value};

const MONITOR: &str = "/api/v1/system-monitor";
const TEST: &str = "/api/v1/system-monitor/test";
const CHANNELS: &str = "/api/v1/notification-channels";

#[tokio::test]
async fn monitor_round_trip_and_simulation_are_independent() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    let reader = limited_session(&["settings:read"]);
    let config = json!({"enabled":true,"notify_email":"","thresholds":{"queue":10,"custom":{"tag":"internal-threshold-tag"}}});
    assert_eq!(
        h.request("PUT", MONITOR, Some(&reader), Some(config.clone()))
            .await
            .0,
        403
    );
    assert_eq!(h.request("POST", TEST, Some(&reader), None).await.0, 403);
    let (status, reply) = h.request("PUT", MONITOR, t, Some(config.clone())).await;
    assert_eq!(status, 200);
    assert_eq!(reply["data"], config);
    for invalid in [Value::Null, json!([]), json!(false), json!("{}"), json!(1)] {
        let mut bad = config.clone();
        bad["thresholds"] = invalid;
        assert_eq!(h.request("PUT", MONITOR, t, Some(bad)).await.0, 400);
    }
    let (_, reply) = h.request("GET", MONITOR, Some(&reader), None).await;
    assert_eq!(reply["data"], config);
    h.assert_audit(
        &owner,
        "system_monitor.update",
        true,
        &["internal-threshold-tag"],
    )
    .await;
    let (status, reply) = h.request("POST", TEST, t, None).await;
    assert_eq!(status, 200);
    assert_eq!(reply["data"]["simulated"], true);
    h.assert_audit(&owner, "notification_channel.test", true, &[])
        .await;
    assert_eq!(h.request("GET", MONITOR, t, None).await.1["data"], config);
}

struct FakeNotifier;

#[async_trait::async_trait]
impl Notifier for FakeNotifier {
    fn check(&self, _: &Destination) -> DomainResult<()> {
        Ok(())
    }
    async fn send(&self, dest: &Destination, _: &Notification) -> DomainResult<String> {
        if dest.target.ends_with("/ok") {
            Ok("received".into())
        } else {
            Err(DomainError::upstream("unavailable"))
        }
    }
}

#[tokio::test]
async fn live_test_audits_unavailable_success_and_partial_failure() {
    let Some(h) = Harness::setup_with(|svc| {
        svc.integrations.mail_server_simulated = false;
        svc.notifier = std::sync::Arc::new(FakeNotifier);
    })
    .await
    else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    assert_eq!(h.request("POST", TEST, t, None).await.0, 409);
    h.assert_audit(&owner, "notification_channel.test", false, &[])
        .await;
    let secret = "test-delivery-credential";
    for (name, result) in [("ok", 200), ("broken", 502)] {
        let channel = json!({"name":name,"kind":"webhook","target":format!("https://example.org/{name}"),"secret":secret});
        assert_eq!(h.request("POST", CHANNELS, t, Some(channel)).await.0, 201);
        let (status, reply) = h.request("POST", TEST, t, None).await;
        assert_eq!(status, result);
        assert!(reply.to_string().contains("received"));
        assert!(!reply.to_string().contains(secret));
        if result == 502 {
            assert!(reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("broken failed"));
        }
        h.assert_audit(
            &owner,
            "notification_channel.test",
            result == 200,
            &[secret],
        )
        .await;
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_entries WHERE action='notification_channel.test' AND NOT success",
    )
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn evidence_distinguishes_empty_missing_and_multiple_records() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    h.exec("WITH a AS (INSERT INTO monitoring_accounts (provider,host,username,password) VALUES ('test','fixture','fixture','unused') RETURNING id)
        INSERT INTO monitoring_probes (account_id,subject,token) SELECT id,'subject','unique' FROM a").await;
    let (_, reply) = h.request("GET", "/api/v1/monitoring/probes", t, None).await;
    let id = reply["data"][0]["id"].as_str().unwrap();
    let raw = format!("/api/v1/monitoring/probes/{id}/raw");
    let events = format!("/api/v1/monitoring/probes/{id}/events");
    assert_eq!(
        h.request("GET", &raw, t, None).await.1["data"],
        json!({"raw":null})
    );
    assert_eq!(
        h.request("GET", &events, t, None).await.1["data"],
        json!([])
    );
    h.exec("UPDATE monitoring_probes SET raw_message='<b>inert</b>'")
        .await;
    h.exec("INSERT INTO monitoring_probe_events (probe_id,event) SELECT id,'fetched' FROM monitoring_probes").await;
    assert_eq!(
        h.request("GET", &raw, t, None).await.1["data"]["raw"],
        "<b>inert</b>"
    );
    assert_eq!(
        h.request("GET", &events, t, None).await.1["data"][0]["event"],
        "fetched"
    );
    h.exec("DELETE FROM monitoring_probes").await;
    for path in [&events, &raw] {
        assert_eq!(h.request("GET", path, t, None).await.0, 404);
    }
    h.exec("INSERT INTO dmarc_reports (domain,report_id) VALUES ('example.org','first'),('example.org','second')").await;
    h.exec("INSERT INTO dmarc_records (report_id,source_ip,count) SELECT r.id,ip,5 FROM dmarc_reports r CROSS JOIN (VALUES ('192.0.2.1'),('192.0.2.2')) AS a(ip) WHERE r.report_id='first'").await;
    let (_, page) = h
        .request("GET", "/api/v1/dmarc/reports?page_size=1&q=first", t, None)
        .await;
    assert_eq!(page["data"][0]["records"].as_array().unwrap().len(), 2);
    let (_, global) = h.request("GET", "/api/v1/dmarc/domains", t, None).await;
    assert_eq!(
        global["data"],
        json!([{"domain":"example.org","reports":2}])
    );
}
