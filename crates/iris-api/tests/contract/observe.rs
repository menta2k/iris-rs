//! T061 — contract tests for `/mail-records`, `/mail-records/{id}/next-attempt`,
//! `/worker-errors`, and `/events/stream`.

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn mail_records_list_is_rbac_gated_and_paginated() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Seed a couple of records directly (the ingest path is covered in unit tests).
    h.exec("INSERT INTO mail_records (kumo_id, type, recipient, domain) VALUES ('k1','Delivery','a@x.com','x.com')").await;
    h.exec("INSERT INTO mail_records (kumo_id, type, recipient, domain, classification) VALUES ('k2','Bounce','b@y.com','y.com','BadMailbox')").await;

    let (status, body) = h
        .request("GET", "/api/v1/mail-records", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["meta"]["total"], 2);
    assert_eq!(body["data"].as_array().unwrap().len(), 2);

    // Filter by type.
    let (status, body) = h
        .request("GET", "/api/v1/mail-records?kind=Bounce", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["classification"], "BadMailbox");

    // Unauthenticated → 401.
    let (status, _) = h.request("GET", "/api/v1/mail-records", None, None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn mail_record_detail_and_next_attempt() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec("INSERT INTO mail_records (id, kumo_id, type, recipient, next_attempt) VALUES ('11111111-1111-1111-1111-111111111111','k9','TransientFailure','c@z.com', now() + interval '5 minutes')").await;

    let (status, body) = h
        .request(
            "GET",
            "/api/v1/mail-records/11111111-1111-1111-1111-111111111111",
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["kumo_id"], "k9");

    let (status, body) = h
        .request(
            "GET",
            "/api/v1/mail-records/11111111-1111-1111-1111-111111111111/next-attempt",
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert!(
        body["data"]["next_attempt"].is_string(),
        "next_attempt present"
    );

    let (status, _) = h
        .request(
            "GET",
            "/api/v1/mail-records/22222222-2222-2222-2222-222222222222",
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 404, "unknown id → 404");
}

#[tokio::test]
async fn worker_errors_listing() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec("INSERT INTO worker_error_logs (worker, error) VALUES ('log-stream','boom')")
        .await;

    let (status, body) = h
        .request("GET", "/api/v1/worker-errors", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["worker"], "log-stream");
    assert_eq!(body["data"][0]["error"], "boom");
}

#[tokio::test]
async fn events_stream_requires_auth() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    // The authenticated response is a long-lived SSE stream, so we only assert
    // the endpoint is wired and rejects unauthenticated access (fast path,
    // decided before any streaming begins).
    let (status, _) = h.request("GET", "/api/v1/events/stream", None, None).await;
    assert_eq!(status, 401, "events stream must require auth");
    let _ = json!({});
}

#[tokio::test]
async fn activity_and_mail_investigation_filters() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let token = h.owner_token().await;
    let t = Some(token.as_str());
    h.exec("INSERT INTO mail_records (kumo_id,type,sender,egress_source,occurred_at) VALUES ('first','Delivery','sample@example.test','west',now()), ('second','Bounce','sample@example.test','east',now()), ('old','Delivery','sample@example.test','west','2000-01-01')").await;
    let (status, page) = h
        .request(
            "GET",
            "/api/v1/mail-records?q=sample&source=west&since=2020-01-01T00:00:00Z",
            t,
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(page["meta"]["total"], 1);
    assert_eq!(page["data"][0]["kumo_id"], "first");
    let (status, body) = h
        .request("GET", "/api/v1/dashboard/activity?hours=6", t, None)
        .await;
    assert_eq!(status, 200);
    assert!(body["end"].is_string());
    assert!(body["data"].is_array());
    assert_eq!(
        h.request("GET", "/api/v1/dashboard/activity?hours=2000", t, None)
            .await
            .0,
        400
    );
}
