//! Spec 009 US4 — `GET /workers`, the dashboard flag and the metrics.

use axum::body::Body;
use axum::http::Request;
use iris_api::StreamStatus;
use iris_core::DomainError;
use tower::ServiceExt;

use crate::support::Harness;

const URI: &str = "/api/v1/workers";

async fn add(h: &Harness, node: &str, state: &str, age_secs: u32) {
    h.exec(&format!(
        "INSERT INTO worker_status (node_id, worker, state, heartbeat_at, started_at, restarts, last_error)
         VALUES ('{node}', 'log-stream', '{state}', now() - interval '{age_secs} seconds', now(), 3, 'refused')"
    ))
    .await;
}

fn stream() -> StreamStatus {
    StreamStatus {
        stream: "iris.mail.events".into(),
        waiting: None,
        unacknowledged: 3,
        oldest_age_secs: Some(4),
        dead_lettered: 1,
    }
}

async fn metrics(h: &Harness, token: &str) -> String {
    let req = Request::get("/api/v1/metrics")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = h.app.clone().oneshot(req).await.unwrap();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn workers_and_streams_are_listed() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    h.set_streams(Ok(vec![stream()]));
    add(&h, "n1", "running", 5).await;
    let t = h.owner_token().await;
    let (status, body) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(status, 200, "{body}");
    let d = &body["data"];
    let w = &d["workers"][0];
    assert_eq!(
        (&w["node_id"], &w["worker"]),
        (&"n1".into(), &"log-stream".into())
    );
    assert_eq!(
        (&w["state"], &w["stalled"]),
        (&"running".into(), &false.into())
    );
    assert_eq!(
        (&w["restarts"], &w["last_error"]),
        (&3.into(), &"refused".into())
    );
    assert!(w["heartbeat_at"].is_string() && w["started_at"].is_string());
    assert!(w["last_success_at"].is_null());
    let s = &d["streams"][0];
    assert!(s["waiting"].is_null(), "unknown is not zero");
    assert_eq!(
        (&s["unacknowledged"], &s["oldest_age_secs"]),
        (&3.into(), &4.into())
    );
    assert_eq!(s["dead_lettered"], 1);
    assert_eq!(
        (&d["healthy"], &d["streams_error"]),
        (&true.into(), &().into())
    );
}

#[tokio::test]
async fn any_problem_makes_processing_unhealthy() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for (state, age, healthy) in [
        ("running", 5, true),
        ("starting", 5, true),
        ("stopped", 500, true),
        ("waiting", 5, false),
        ("running", 61, false),
    ] {
        h.exec("DELETE FROM worker_status").await;
        add(&h, "n1", state, age).await;
        let (_, body) = h.request("GET", URI, Some(&t), None).await;
        assert_eq!(body["data"]["healthy"], healthy, "{state} {age}s");
        let dashboard = "/api/v1/dashboard/summary";
        let (_, body) = h.request("GET", dashboard, Some(&t), None).await;
        assert_eq!(body["data"]["workers_healthy"], healthy, "{state} {age}s");
    }
}

#[tokio::test]
async fn an_unreachable_event_store_is_reported_not_an_error() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    h.set_streams(Err(DomainError::dependency("redis: connection refused")));
    let t = h.owner_token().await;
    let (status, body) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(status, 200);
    let d = &body["data"];
    assert_eq!(d["streams"], serde_json::json!([]));
    assert_eq!(d["streams_error"], "redis: connection refused");
    assert_eq!(d["healthy"], false);
    assert!(
        metrics(&h, &t).await.contains("iris_worker_up"),
        "still served"
    );
}

#[tokio::test]
async fn metrics_cover_workers_and_streams() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    h.set_streams(Ok(vec![stream()]));
    add(&h, "n1", "running", 5).await;
    add(&h, r#"n"2\"#, "running", 90).await;
    h.exec("INSERT INTO suppression_cache_sync (address) VALUES ('a@b.c')")
        .await;
    let t = h.owner_token().await;
    let text = metrics(&h, &t).await;
    for line in [
        r#"iris_worker_up{node="n1",worker="log-stream"} 1"#,
        r#"iris_worker_up{node="n\"2\\",worker="log-stream"} 0"#,
        r#"iris_worker_restarts_total{node="n1",worker="log-stream"} 3"#,
        r#"iris_stream_unacknowledged{stream="iris.mail.events"} 3"#,
        r#"iris_stream_oldest_age_seconds{stream="iris.mail.events"} 4"#,
        "iris_suppression_sync_pending 1",
        "iris_buffer_pending_events 0",
    ] {
        assert!(text.lines().any(|l| l == line), "{line} not in:\n{text}");
    }
    let unknown = "iris_stream_waiting{";
    assert!(!text.contains(unknown), "an unknown value is left out");
}

#[tokio::test]
async fn the_permission_is_required() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let (status, _) = h.request("GET", URI, None, None).await;
    assert_eq!(status, 401);
    h.exec("DELETE FROM role_permissions WHERE permission = 'worker-logs:read'")
        .await;
    let t = h.token_for_role("viewer").await;
    let (status, _) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn the_endpoints_are_documented() {
    let doc =
        serde_json::to_value(<iris_api::routes::ApiDoc as utoipa::OpenApi>::openapi()).unwrap();
    for (path, method) in [
        (URI, "get"),
        ("/api/v1/global-settings", "get"),
        ("/api/v1/global-settings", "put"),
    ] {
        assert!(doc["paths"][path][method].is_object(), "{method} {path}");
    }
}
