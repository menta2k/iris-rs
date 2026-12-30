//! Injection on a port of its own, away from the admin API (spec 035 US3).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::json;
use tower::ServiceExt;
use utoipa::OpenApi;

use crate::support::Harness;

const INJECTION: [&str; 3] = ["/api/v1/inject", "/api/v1/send.json", "/api/inject"];

async fn status(app: &Router, method: &str, uri: &str, token: &str, body: &str) -> StatusCode {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn the_injection_port_has_nothing_of_the_admin_api() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let doc = serde_json::to_value(iris_api::routes::ApiDoc::openapi()).unwrap();
    let mut asked = 0;
    let documented = doc["paths"].as_object().unwrap();
    let mut routes: Vec<(String, String)> = documented
        .iter()
        .flat_map(|(path, methods)| {
            let methods = methods.as_object().unwrap().keys();
            methods.map(move |m| (m.to_uppercase(), path.clone()))
        })
        .collect();
    for path in [
        "/",
        "/index.html",
        "/login",
        "/metrics",
        "/openapi.json",
        "/api/v1/auth/login",
        "/api/v1/users",
        "/api/v1/listeners",
        "/api/v1/metrics",
        "/api/v1/events/stream",
        "/api/v1/injection-credentials",
        "/api/v1/cluster/leader-health",
    ] {
        routes.extend(["GET", "POST"].map(|m| (m.to_string(), path.to_string())));
    }
    for (method, path) in routes {
        if INJECTION.contains(&path.as_str()) || path.starts_with("/health") {
            continue;
        }
        let answer = status(&h.injection_app, &method, &path, &t, "{}").await;
        assert_eq!(answer, 404, "{method} {path}");
        asked += 1;
    }
    assert!(asked > 80, "{asked}");
    for path in ["/health", "/health/traffic"] {
        assert_eq!(
            status(&h.injection_app, "GET", path, "", "").await,
            200,
            "{path}"
        );
    }
}

#[tokio::test]
async fn injection_is_on_one_port_only() {
    let own = |s: &mut iris_api::Services| s.injection_address = Some("0.0.0.0:8025".into());
    let (Some(shared), Some(own)) = (Harness::setup().await, Harness::setup_with(own).await) else {
        return;
    };
    let message = json!({ "subject": "s", "text": "t", "from_email": "a@example.com",
        "to": [{ "email": "b@example.net" }] });
    let new = json!({ "username": "u", "password": "pw", "message": message }).to_string();
    let old = json!({ "username": "u", "password": "pw", "recipients": ["b@example.net"],
        "message": "From: a@example.com\n\nhi" })
    .to_string();
    for (h, app, taken) in [
        (&shared, &shared.app, true),
        (&own, &own.app, false),
        (&own, &own.injection_app, true),
    ] {
        let t = h.owner_token().await;
        let credential = json!({ "name": "c", "username": "u", "password": "pw" });
        h.request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&t),
            Some(credential),
        )
        .await;
        for (path, body, ok) in [
            (INJECTION[0], &old, 202),
            (INJECTION[1], &new, 200),
            (INJECTION[2], &new, 200),
        ] {
            let expected = if taken { ok } else { 404 };
            assert_eq!(
                status(app, "POST", path, "", body).await,
                expected,
                "{path}"
            );
        }
    }
    let t = own.owner_token().await;
    let (_, report) = own
        .request("POST", "/api/v1/tools/self-test", Some(&t), None)
        .await;
    assert!(report.to_string().contains("listens on 0.0.0.0:8025"));
}
