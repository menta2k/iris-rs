//! T071 — contract tests for the deliverability endpoints.

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn dkim_generate_and_toggle() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/dkim-domains",
            Some(&t),
            Some(json!({
                "domain": "example.com", "selector": "s1"
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    // The TXT record is returned; the private key is NEVER surfaced.
    assert!(body["data"]["txt_record"]
        .as_str()
        .unwrap()
        .contains("v=DKIM1"));
    assert!(body["data"].get("private_key").is_none());
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/dkim-domains", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    let (status, body) = h
        .request(
            "PATCH",
            &format!("/api/v1/dkim-domains/{id}/enabled"),
            Some(&t),
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["enabled"], false);
}

#[tokio::test]
async fn suppressions_crud_and_ttl() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/suppressions",
            Some(&t),
            Some(json!({
                "address": "blocked@example.com", "reason": "manual test", "ttl_secs": 3600
            })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/suppressions", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["meta"]["total"], 1);
    assert!(
        body["data"][0]["expires_at"].is_string(),
        "TTL recorded as expiry"
    );

    let (status, _) = h
        .request(
            "DELETE",
            &format!("/api/v1/suppressions/{id}"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 204);
    let (_, body) = h
        .request("GET", "/api/v1/suppressions", Some(&t), None)
        .await;
    assert_eq!(body["meta"]["total"], 0);
}

#[tokio::test]
async fn suppression_zero_ttl_is_permanent() {
    // ttl_secs = 0 means a permanent entry (no expiry), not "expires now".
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/suppressions",
            Some(&t),
            Some(json!({ "address": "perm@example.com", "reason": "forever", "ttl_secs": 0 })),
        )
        .await;
    assert_eq!(status, 201);

    let (_, body) = h
        .request("GET", "/api/v1/suppressions", Some(&t), None)
        .await;
    assert!(
        body["data"][0]["expires_at"].is_null(),
        "ttl_secs=0 must be permanent (expires_at null), got {}",
        body["data"][0]["expires_at"]
    );
}

#[tokio::test]
async fn tls_policy_upsert_validates_mode() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request(
            "POST",
            "/api/v1/tls-policies",
            Some(&t),
            Some(json!({ "domain": "broken.example", "mode": "relax" })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["mode"], "relax");

    let (status, _) = h
        .request(
            "POST",
            "/api/v1/tls-policies",
            Some(&t),
            Some(json!({ "domain": "x.example", "mode": "bogus" })),
        )
        .await;
    assert_eq!(status, 400, "invalid mode rejected");
}

#[tokio::test]
async fn feedback_loop_upsert_and_verify() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h.request("POST", "/api/v1/feedback-loops", Some(&t), Some(json!({
        "domain": "example.com", "endpoint": "https://fbl.example/report", "require_verification": true
    }))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["verified"], false);
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request(
            "POST",
            &format!("/api/v1/feedback-loops/{id}/verify"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["verified"], true);
}

#[tokio::test]
async fn dmarc_reports_and_bounces_views() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Seed a DMARC report + a bounce mail record.
    h.exec("INSERT INTO dmarc_reports (org_name, report_id, domain) VALUES ('google.com','r1','example.com')").await;
    h.exec("INSERT INTO mail_records (kumo_id, type, recipient, domain) VALUES ('b1','Bounce','x@example.com','example.com')").await;

    let (status, body) = h
        .request("GET", "/api/v1/dmarc/reports", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["report_id"], "r1");

    let (_, body) = h
        .request("GET", "/api/v1/dmarc/domains", Some(&t), None)
        .await;
    assert_eq!(body["data"][0]["domain"], "example.com");

    let (status, body) = h.request("GET", "/api/v1/bounces", Some(&t), None).await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
}

/// Its callers may suppress addresses anyway, so they are trusted; bounces from
/// the network are not.
#[tokio::test]
async fn an_authorised_caller_can_hand_over_a_bounce() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let uri = "/api/v1/dsn-messages/ingest";
    let body = json!({
        "verp": "bounce+bob=sink.test@bounce.test",
        "raw": "Action: failed\nStatus: 5.1.1\nDiagnostic-Code: smtp; 550 5.1.1 user unknown\n",
    });
    let t = h.owner_token().await;
    let viewer = h.token_for_role("viewer").await;
    let (status, _) = h
        .request("POST", uri, Some(&viewer), Some(body.clone()))
        .await;
    assert_eq!(status, 403);
    let (status, reply) = h.request("POST", uri, Some(&t), Some(body)).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["recipient"], "bob@sink.test");
    assert_eq!(reply["suppressed"], true);
}

#[tokio::test]
async fn dmarc_domain_scope_is_exact_and_is_applied_before_pagination() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let mail = h.token_with("mail:read").await;
    let dkim = h.token_with("dkim:read").await;
    h.exec(
        "INSERT INTO dmarc_reports (org_name, report_id, domain, received_at) VALUES
        ('example.test', 'wanted', 'EXAMPLE.TEST', now() - interval '1 day'),
        ('example.test', 'other', 'sub.example.test', now()),
        ('example.test', 'another', 'unrelated.test', now())",
    )
    .await;
    let path = "/api/v1/dmarc/reports?domain=Example.Test.&page_size=1&q=example";
    let (status, body) = h.request("GET", path, Some(&mail), None).await;
    assert_eq!(status, 200);
    assert_eq!(body["meta"]["total"], 1);
    assert_eq!(body["data"][0]["report_id"], "wanted");
    assert_eq!(h.request("GET", path, Some(&dkim), None).await.0, 403);
    let invalid = "/api/v1/dmarc/reports?domain=%2F";
    assert_eq!(h.request("GET", invalid, Some(&mail), None).await.0, 400);
}
