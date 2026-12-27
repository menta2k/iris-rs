//! Retention endpoints (spec 010 US5).

use axum::http::StatusCode;
use serde_json::{json, Value};

use crate::support::Harness;

const PATH: &str = "/api/v1/retention";

#[tokio::test]
async fn runs_after_it_is_confirmed() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (run, confirm) = (format!("{PATH}/run"), format!("{PATH}/confirm"));
    h.exec("UPDATE retention_state SET confirmed_at = NULL")
        .await;
    h.exec(
        "INSERT INTO mail_records (occurred_at, kumo_id, type)
         VALUES (now() - interval '60 days', 'old', 'Delivery'), (now(), 'new', 'Delivery')",
    )
    .await;
    let policy =
        json!({ "table_name": "mail_records", "compress_after_days": 7, "drop_after_days": 30 });
    let (status, body) = h.request("PUT", PATH, Some(&t), Some(policy)).await;
    assert_eq!(status, 200, "{body}");

    let (status, _) = h.request("POST", &run, Some(&t), None).await;
    assert_eq!(status, 409);
    let (status, _) = h.request("POST", &confirm, Some(&t), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = h.request("POST", &run, Some(&t), None).await;
    assert_eq!(status, 200, "{body}");
    let dropped = |list: &Value| {
        let mut all = list.as_array().unwrap().iter();
        all.find(|r| r["table"] == "mail_records").unwrap()["dropped"].clone()
    };
    assert_eq!(dropped(&body["data"]), 1, "{body}");

    let state = format!("{PATH}/state");
    let (_, body) = h.request("GET", &state, Some(&t), None).await;
    assert!(body["data"]["confirmed_at"].is_string() && body["data"]["last_run_at"].is_string());
    assert_eq!(dropped(&body["data"]["last_result"]), 1);
}

#[tokio::test]
async fn unusable_policies_and_readers_are_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for (table, compress, drop) in [
        ("users", 7, 90),
        ("mail_records", 0, 90),
        ("mail_records", 90, 7),
    ] {
        let body = json!({ "table_name": table, "compress_after_days": compress, "drop_after_days": drop });
        let (status, _) = h.request("PUT", PATH, Some(&t), Some(body)).await;
        assert_eq!(status, 400, "{table} {compress} {drop}");
    }
    let viewer = h.token_for_role("viewer").await;
    for action in ["run", "confirm"] {
        let path = format!("{PATH}/{action}");
        assert_eq!(h.request("POST", &path, Some(&viewer), None).await.0, 403);
    }
}
