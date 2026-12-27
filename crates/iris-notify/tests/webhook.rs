//! Webhooks against a local receiver.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::Redirect;
use axum::routing::post;
use axum::Router;
use hmac::{Hmac, Mac};
use iris_core::{Destination, ErrorKind, Notification, Notifier};
use iris_notify::LiveNotifier;
use serde_json::{json, Value};

const SECRET: &str = "a-long-enough-secret";
type Seen = Arc<Mutex<Vec<(HeaderMap, String)>>>;

async fn receiver() -> (Seen, String) {
    let seen = Seen::default();
    let keep = seen.clone();
    let app = Router::new()
        .route(
            "/ok",
            post(move |h: HeaderMap, body: String| async move {
                keep.lock().unwrap().push((h, body));
                "thanks"
            }),
        )
        .route(
            "/no",
            post(|| async { (StatusCode::FORBIDDEN, "go\naway") }),
        )
        .route("/moved", post(|| async { Redirect::temporary("/ok") }))
        .route(
            "/slow",
            post(|| async { tokio::time::sleep(Duration::from_secs(5)).await }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (seen, url)
}

fn local() -> LiveNotifier {
    LiveNotifier {
        allow_http: true,
        allow_private: true,
        timeout: Duration::from_millis(500),
        ..LiveNotifier::default()
    }
}

fn to(url: &str) -> Destination {
    Destination {
        kind: "webhook".into(),
        target: url.into(),
        config: json!({}),
        secret: Some(SECRET.into()),
    }
}

fn test() -> Notification {
    Notification {
        event: "test".into(),
        subject: "Hello".into(),
        text: "It works".into(),
        ..Notification::default()
    }
}

#[tokio::test]
async fn the_receiver_can_verify_the_sender() {
    let (seen, url) = receiver().await;
    let answer = local().send(&to(&format!("{url}/ok")), &test()).await;
    assert_eq!(answer.unwrap(), "200 OK thanks");

    let (headers, body) = seen.lock().unwrap().remove(0);
    let timestamp = headers["x-iris-timestamp"].to_str().unwrap();
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(format!("{timestamp}.{body}").as_bytes());
    let expected = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    assert_eq!(headers["x-iris-signature"], expected);
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (&body["event"], &body["text"]),
        (&json!("test"), &json!("It works"))
    );
    assert!(body["id"].is_string() && body.get("incident").is_none());

    let id = uuid::Uuid::from_u128(7);
    let notification = Notification {
        id: Some(id),
        incident: Some(json!({ "id": 3 })),
        ..test()
    };
    let target = to(&format!("{url}/ok"));
    local().send(&target, &notification).await.unwrap();
    let body: Value = serde_json::from_str(&seen.lock().unwrap().remove(0).1).unwrap();
    assert_eq!(
        (&body["id"], &body["incident"]["id"]),
        (&json!(id), &json!(3))
    );
}

#[tokio::test]
async fn failures_are_reported() {
    let (seen, url) = receiver().await;
    for (path, reason) in [
        ("/no", "403 Forbidden goaway"),
        ("/moved", "redirect"),
        ("/slow", "did not answer in time"),
    ] {
        let target = to(&format!("{url}{path}"));
        let e = local().send(&target, &test()).await.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Upstream);
        assert!(e.message.contains(reason), "{e}");
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "the redirect is not followed"
    );

    let closed = to("http://127.0.0.1:1/token-in-path");
    let e = local().send(&closed, &test()).await.unwrap_err();
    assert!(!e.message.contains("token-in-path"), "{e}");
}

#[tokio::test]
async fn internal_addresses_are_refused_also_behind_a_name() {
    let (seen, url) = receiver().await;
    let strict = LiveNotifier {
        allow_http: true,
        ..LiveNotifier::default()
    };
    for target in [
        format!("{url}/ok"),
        "http://127.0.0.1/".into(),
        "http://[::1]/".into(),
    ] {
        let e = strict.send(&to(&target), &test()).await.unwrap_err();
        assert!(e.message.contains("is private"), "{e}");
    }
    assert!(seen.lock().unwrap().is_empty());
    let metadata = to("http://169.254.169.254/latest");
    assert!(local().check(&metadata).is_err(), "never");
}

#[test]
fn unusable_settings_are_refused() {
    let notifier = LiveNotifier::default();
    assert!(notifier.check(&to("https://hooks.example/x")).is_ok());
    for url in [
        "",
        "http://hooks.example",
        "ftp://x.example",
        "https://u:p@hooks.example",
    ] {
        assert!(notifier.check(&to(url)).is_err(), "{url}");
    }
    let short = Destination {
        secret: Some("short".into()),
        ..to("https://hooks.example")
    };
    assert!(notifier.check(&short).is_err());
    let kind = Destination {
        kind: "sms".into(),
        ..to("x")
    };
    assert!(notifier.check(&kind).is_err());
    assert!(!format!("{kind:?}").contains(SECRET));
}
