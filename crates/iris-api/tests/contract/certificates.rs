//! Certificates, the ACME account and DNS providers (spec 010 US3).

use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::support::Harness;

const TOKEN: &str = "cf-secret-token";
const PROVIDERS: &str = "/api/v1/dns-providers";
const CERTIFICATES: &str = "/api/v1/acme/certificates";
const ACCOUNT: &str = "/api/v1/acme/account";

/// Like Cloudflare, with one zone.
async fn cloudflare() -> String {
    let zones = get(|h: HeaderMap| async move {
        if h["authorization"] == format!("Bearer {TOKEN}") {
            let zone = json!([{ "id": "z", "name": "example.com" }]);
            (axum::http::StatusCode::OK, Json(json!({ "result": zone })))
        } else {
            let errors = json!([{ "message": "Invalid API Token" }]);
            let status = axum::http::StatusCode::FORBIDDEN;
            (status, Json(json!({ "errors": errors })))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route("/zones", zones);
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

async fn live() -> Option<Harness> {
    let url = cloudflare().await;
    Harness::setup_with(|s| {
        s.integrations.mail_server_simulated = false;
        s.cloudflare_api_url = url;
    })
    .await
}

fn provider(name: &str, token: &str) -> Value {
    json!({ "name": name, "driver": "cloudflare", "api_token": token })
}

#[tokio::test]
async fn from_nothing_to_a_queued_certificate() {
    let Some(h) = live().await else { return };
    let t = h.owner_token().await;
    let call = |method: &'static str, path: String, body: Option<Value>| {
        let (h, t) = (&h, &t);
        async move { h.request(method, &path, Some(t), body).await }
    };
    let request = json!({ "domain": "MX.example.com." });
    let (status, _) = call("POST", CERTIFICATES.into(), Some(request.clone())).await;
    assert_eq!(status, 409, "no account yet");

    let (status, body) = call("GET", ACCOUNT.into(), None).await;
    assert_eq!(
        (status, &body["data"]),
        (200.try_into().unwrap(), &Value::Null)
    );
    for (email, url) in [
        ("nobody", "https://ca.test/dir"),
        ("a@b.c", "http://ca.test/dir"),
    ] {
        let body = json!({ "email": email, "directory_url": url });
        assert_eq!(call("PUT", ACCOUNT.into(), Some(body)).await.0, 400);
    }
    let account = json!({ "email": "ops@example.com", "directory_url": "https://ca.test/dir" });
    let (status, body) = call("PUT", ACCOUNT.into(), Some(account)).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"]["registered"], false);

    let (status, body) = call("POST", PROVIDERS.into(), Some(provider("cf", TOKEN))).await;
    assert_eq!(status, 201, "{body}");
    let provider_path = format!("{PROVIDERS}/{}", body["data"]["id"].as_str().unwrap());

    let (status, body) = call("POST", CERTIFICATES.into(), Some(request.clone())).await;
    assert_eq!(status, 202, "{body}");
    let c = &body["data"];
    assert_eq!(
        (&c["status"], &c["domain"]),
        (&json!("pending"), &json!("mx.example.com"))
    );
    assert_eq!(c["cert_path"], "/tls/mx.example.com/fullchain.pem");
    assert_eq!(c["key_path"], "/tls/mx.example.com/key.pem");
    assert!(c.get("simulated").is_none());
    let path = format!("{CERTIFICATES}/{}", c["id"].as_str().unwrap());
    assert_eq!(
        call("POST", CERTIFICATES.into(), Some(request)).await.0,
        409
    );

    assert_eq!(call("POST", format!("{path}/renew"), None).await.0, 202);
    assert_eq!(
        call("DELETE", provider_path.clone(), None).await.0,
        409,
        "in use"
    );
    assert_eq!(call("DELETE", path.clone(), None).await.0, 204);
    assert_eq!(call("POST", format!("{path}/renew"), None).await.0, 404);
    assert_eq!(call("DELETE", provider_path, None).await.0, 204);
}

#[tokio::test]
async fn invalid_requests_are_refused() {
    let Some(h) = live().await else { return };
    let t = h.owner_token().await;
    let long = "x".repeat(65);
    for body in [
        provider("", TOKEN),
        provider(&long, TOKEN),
        provider("p", " "),
        json!({ "name": "p", "driver": "route53", "api_token": TOKEN }),
    ] {
        let (status, _) = h.request("POST", PROVIDERS, Some(&t), Some(body)).await;
        assert_eq!(status, 400);
    }
    let account = json!({ "email": "ops@example.com", "directory_url": "https://ca.test/dir" });
    h.request("PUT", ACCOUNT, Some(&t), Some(account)).await;
    for name in ["one", "two"] {
        let body = Some(provider(name, TOKEN));
        h.request("POST", PROVIDERS, Some(&t), body).await;
    }
    for body in [
        json!({ "domain": "../etc" }),
        json!({ "domain": "mx.example.com" }), // which provider?
        json!({ "domain": "mx.example.com", "dns_provider_id": uuid::Uuid::new_v4() }),
    ] {
        let (status, _) = h.request("POST", CERTIFICATES, Some(&t), Some(body)).await;
        assert_eq!(status, 400);
    }
}

#[tokio::test]
async fn the_test_button_reports_what_the_provider_says() {
    let Some(h) = live().await else { return };
    let t = h.owner_token().await;
    for (name, token, status, text) in [
        ("good", TOKEN, 200, "example.com"),
        ("bad", "wrong-secret", 502, "Invalid API Token"),
    ] {
        let body = Some(provider(name, token));
        let (_, body) = h.request("POST", PROVIDERS, Some(&t), body).await;
        assert!(!body.to_string().contains(token));
        let test = format!("{PROVIDERS}/{}/test", body["data"]["id"].as_str().unwrap());
        let (code, body) = h.request("POST", &test, Some(&t), None).await;
        assert_eq!(code, status, "{body}");
        assert!(body.to_string().contains(text), "{body}");
        assert!(!body.to_string().contains(token));
    }
}

#[tokio::test]
async fn reading_is_not_enough_to_change() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.token_for_role("viewer").await;
    let id = uuid::Uuid::new_v4();
    for (method, path) in [
        ("PUT", ACCOUNT.to_string()),
        ("POST", PROVIDERS.to_string()),
        ("POST", CERTIFICATES.to_string()),
        ("POST", format!("{CERTIFICATES}/{id}/renew")),
        ("POST", format!("{PROVIDERS}/{id}/test")),
        ("DELETE", format!("{PROVIDERS}/{id}")),
    ] {
        let body = json!({ "email": "a@b.c", "directory_url": "https://x.y", "domain": "a.b",
            "name": "n", "driver": "cloudflare", "api_token": "t" });
        let (status, _) = h.request(method, &path, Some(&t), Some(body)).await;
        assert_eq!(status, 403, "{method} {path}");
    }
}
