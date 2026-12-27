//! Notification channels (spec 010 US4).

use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};

use crate::support::Harness;

const CHANNELS: &str = "/api/v1/notification-channels";
const SECRET: &str = "signing-secret-of-the-test";

/// `/ok` accepts, `/broken` fails. Keeps the signatures.
async fn receiver() -> (Arc<Mutex<Vec<String>>>, String) {
    let seen = Arc::new(Mutex::new(vec![]));
    let keep = seen.clone();
    let accept = post(move |h: HeaderMap| async move {
        let signature = h["x-iris-signature"].to_str().unwrap().to_string();
        keep.lock().unwrap().push(signature);
        "got it"
    });
    let broken = post(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "out of order") });
    let app = Router::new().route("/ok", accept).route("/broken", broken);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (seen, url)
}

async fn live() -> Option<Harness> {
    Harness::setup_with(|s| s.integrations.mail_server_simulated = false).await
}

fn webhook(name: &str, url: &str) -> Value {
    json!({ "name": name, "kind": "webhook", "target": url, "secret": SECRET })
}

fn email(host: &str, secret: Option<&str>) -> Value {
    json!({ "name": "mail", "kind": "email", "target": "ops@example.com", "secret": secret,
        "config": { "smtp_host": host, "smtp_port": 587, "username": "u", "from": "iris@example.com" } })
}

#[tokio::test]
async fn a_test_reports_the_real_result() {
    let Some(h) = live().await else { return };
    let t = h.owner_token().await;
    let (seen, url) = receiver().await;
    let all = "/api/v1/system-monitor/test";
    let (status, _) = h.request("POST", all, Some(&t), None).await;
    assert_eq!(status, 409, "no channel");

    for (path, expected, text) in [("ok", 200, "got it"), ("broken", 502, "out of order")] {
        let body = webhook(path, &format!("{url}/{path}"));
        let (status, body) = h.request("POST", CHANNELS, Some(&t), Some(body)).await;
        assert_eq!(status, 201, "{body}");
        assert!(!body.to_string().contains(SECRET));
        assert_eq!(body["data"]["has_secret"], true);
        let test = format!("{CHANNELS}/{}/test", body["data"]["id"].as_str().unwrap());
        let (status, body) = h.request("POST", &test, Some(&t), None).await;
        assert_eq!(status, expected, "{body}");
        assert!(body.to_string().contains(text), "{body}");
    }
    assert!(seen.lock().unwrap()[0].starts_with("sha256="));

    let (status, body) = h.request("POST", all, Some(&t), None).await;
    assert_eq!(status, 502, "one of them failed");
    let text = body.to_string();
    assert!(
        text.contains("broken failed") && text.contains("got it"),
        "{text}"
    );
    h.exec("UPDATE notification_channels SET enabled = false WHERE name = 'broken'")
        .await;
    assert_eq!(h.request("POST", all, Some(&t), None).await.0, 200);
}

#[tokio::test]
async fn a_stored_password_cannot_be_sent_elsewhere() {
    let Some(h) = live().await else { return };
    let t = h.owner_token().await;
    let body = Some(email("smtp.example.com", Some("smtp-password")));
    let (status, body) = h.request("POST", CHANNELS, Some(&t), body).await;
    assert_eq!(status, 201, "{body}");
    let path = format!("{CHANNELS}/{}", body["data"]["id"].as_str().unwrap());

    let mut renamed = email("smtp.example.com", None);
    renamed["name"] = json!("renamed");
    let (status, body) = h.request("PUT", &path, Some(&t), Some(renamed)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["has_secret"], true);

    let moved = email("smtp.attacker.example", None);
    let (status, body) = h.request("PUT", &path, Some(&t), Some(moved)).await;
    assert_eq!(status, 400);
    assert!(
        body.to_string().contains("enter the secret again"),
        "{body}"
    );
    let moved = email("smtp2.example.com", Some("new-password"));
    let (status, _) = h.request("PUT", &path, Some(&t), Some(moved)).await;
    assert_eq!(status, 200);

    let (_, body) = h.request("GET", CHANNELS, Some(&t), None).await;
    assert!(!body.to_string().contains("password"), "{body}");
    assert_eq!(h.request("DELETE", &path, Some(&t), None).await.0, 204);
    assert_eq!(h.request("DELETE", &path, Some(&t), None).await.0, 404);
}

#[tokio::test]
async fn unusable_channels_are_refused() {
    let Some(h) = live().await else { return };
    let t = h.owner_token().await;
    let short =
        json!({ "name": "x", "kind": "webhook", "target": "https://a.example", "secret": "x" });
    for body in [
        webhook("", "https://a.example"),
        webhook("x", "not a url"),
        webhook("x", "http://169.254.169.254/"),
        short,
        email("smtp.example.com", None),
        json!({ "name": "x", "kind": "sms", "target": "1" }),
    ] {
        let (status, _) = h.request("POST", CHANNELS, Some(&t), Some(body)).await;
        assert_eq!(status, 400);
    }
    let good = webhook("x", "https://a.example");
    let (status, _) = h
        .request("POST", CHANNELS, Some(&t), Some(good.clone()))
        .await;
    assert_eq!(status, 201);
    let (status, _) = h
        .request("POST", CHANNELS, Some(&t), Some(good.clone()))
        .await;
    assert_eq!(status, 409, "name taken");
    let viewer = h.token_for_role("viewer").await;
    let (status, _) = h.request("POST", CHANNELS, Some(&viewer), Some(good)).await;
    assert_eq!(status, 403);
    h.exec("UPDATE notification_channels SET target = 'https://a.example/T0/token'")
        .await;
    let (_, body) = h.request("GET", CHANNELS, Some(&viewer), None).await;
    assert_eq!(body["data"][0]["target"], "https://a.example/…");
    let (_, body) = h.request("GET", CHANNELS, Some(&t), None).await;
    assert_eq!(body["data"][0]["target"], "https://a.example/T0/token");
}

#[tokio::test]
async fn simulated_tests_send_nothing_and_say_so() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (seen, url) = receiver().await;
    let body = Some(webhook("x", &format!("{url}/ok")));
    let (_, body) = h.request("POST", CHANNELS, Some(&t), body).await;
    let test = format!("{CHANNELS}/{}/test", body["data"]["id"].as_str().unwrap());
    let (status, body) = h.request("POST", &test, Some(&t), None).await;
    assert_eq!(
        (status, &body["data"]),
        (StatusCode::OK, &json!({ "simulated": true }))
    );
    assert!(seen.lock().unwrap().is_empty());
}
