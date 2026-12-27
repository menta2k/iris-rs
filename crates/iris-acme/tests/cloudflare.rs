//! The Cloudflare driver against a small imitation of the API.

use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get};
use axum::{Json, Router};
use iris_acme::{Cloudflare, DnsProvider};
use iris_core::ErrorKind;
use serde_json::{json, Value};

const TOKEN: &str = "very-secret-token";
type Params = Query<std::collections::HashMap<String, String>>;
type Reply = (StatusCode, Json<Value>);

/// Two zones, one within the other, and the TXT records of all zones.
#[derive(Default)]
struct Api {
    records: Mutex<Vec<Value>>,
    limited: bool,
}

fn error(status: StatusCode, message: &str) -> Reply {
    let errors = json!([{ "code": 1, "message": message }]);
    (
        status,
        Json(json!({ "success": false, "errors": errors, "result": null })),
    )
}

fn ok(result: Value) -> Reply {
    (
        StatusCode::OK,
        Json(json!({ "success": true, "errors": [], "result": result })),
    )
}

async fn zones(State(api): State<Arc<Api>>, h: HeaderMap, Query(q): Params) -> Reply {
    if api.limited {
        return error(StatusCode::TOO_MANY_REQUESTS, "slow down");
    }
    if h["authorization"] != format!("Bearer {TOKEN}") {
        return error(StatusCode::FORBIDDEN, "Authentication error");
    }
    let all = [("z1", "example.com"), ("z2", "mail.example.com")];
    let found = all
        .iter()
        .filter(|(_, n)| q.get("name").is_none_or(|x| x == n));
    ok(found.map(|(i, n)| json!({ "id": i, "name": n })).collect())
}

async fn list(State(api): State<Arc<Api>>, Query(q): Params) -> Reply {
    let records = api.records.lock().unwrap();
    ok(records
        .iter()
        .filter(|r| r["name"] == q["name"])
        .cloned()
        .collect())
}

async fn create(
    State(api): State<Arc<Api>>,
    Path(zone): Path<String>,
    Json(mut r): Json<Value>,
) -> Reply {
    let mut records = api.records.lock().unwrap();
    r["id"] = json!(format!("{zone}-r{}", records.len()));
    records.push(r.clone());
    ok(r)
}

async fn remove(State(api): State<Arc<Api>>, Path((_, id)): Path<(String, String)>) -> Reply {
    let mut records = api.records.lock().unwrap();
    let before = records.len();
    records.retain(|r| r["id"] != id);
    if records.len() == before {
        return error(StatusCode::NOT_FOUND, "Record does not exist.");
    }
    ok(json!({ "id": id }))
}

async fn serve(api: Api) -> (Arc<Api>, String) {
    let api = Arc::new(api);
    let app = Router::new()
        .route("/zones", get(zones))
        .route("/zones/:zone/dns_records", get(list).post(create))
        .route("/zones/:zone/dns_records/:id", delete(remove))
        .with_state(api.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (api, url)
}

#[tokio::test]
async fn the_most_specific_zone_gets_the_record() {
    let (api, url) = serve(Api::default()).await;
    let cloudflare = Cloudflare::new(&url, TOKEN).unwrap();
    assert_eq!(cloudflare.zones().await.unwrap().len(), 2);

    let name = "_acme-challenge.mx.mail.example.com";
    let record = cloudflare.set_txt(name, "value").await.unwrap();
    assert_eq!(
        (record.zone_id.as_str(), record.zone.as_str()),
        ("z2", "mail.example.com")
    );
    assert_eq!(api.records.lock().unwrap()[0]["content"], "\"value\"");
    let other = cloudflare.set_txt("_acme-challenge.example.com", "v").await;
    assert_eq!(other.unwrap().zone, "example.com");

    cloudflare.remove_txt(&record).await.unwrap();
    assert_eq!(api.records.lock().unwrap().len(), 1);
    cloudflare.remove_txt(&record).await.unwrap(); // already gone
}

#[tokio::test]
async fn only_records_of_iris_are_replaced() {
    let name = "_acme-challenge.example.com";
    let api = Api::default();
    *api.records.lock().unwrap() = vec![
        json!({ "id": "theirs", "name": name, "content": "x" }),
        json!({ "id": "old", "name": name, "content": "y", "comment": "managed by iris" }),
    ];
    let (api, url) = serve(api).await;
    let cloudflare = Cloudflare::new(&url, TOKEN).unwrap();
    cloudflare.set_txt(name, "new").await.unwrap();
    let left = api.records.lock().unwrap();
    let contents: Vec<_> = left
        .iter()
        .map(|r| r["content"].as_str().unwrap())
        .collect();
    assert_eq!(contents, ["x", "\"new\""]);
}

#[tokio::test]
async fn errors_say_why_without_the_token() {
    let (_, url) = serve(Api::default()).await;
    let unknown = Cloudflare::new(&url, TOKEN).unwrap();
    let e = unknown
        .set_txt("_acme-challenge.other.org", "v")
        .await
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Validation);
    assert!(e.message.contains("cannot see a zone"), "{e}");

    let wrong = Cloudflare::new(&url, "wrong-secret").unwrap();
    let e = wrong.zones().await.unwrap_err();
    assert!(e.message.contains("Authentication error"), "{e}");
    assert!(!format!("{e:?} {wrong:?}").contains("wrong-secret"));

    let (_, url) = serve(Api {
        limited: true,
        ..Api::default()
    })
    .await;
    let e = Cloudflare::new(&url, TOKEN)
        .unwrap()
        .zones()
        .await
        .unwrap_err();
    assert!(e.message.contains("no more requests"), "{e}");

    let down = Cloudflare::new("http://127.0.0.1:1", TOKEN).unwrap();
    let e = down.zones().await.unwrap_err();
    assert!(e.message.contains("cannot reach"), "{e}");
    assert!(Cloudflare::new(&url, "bad\ntoken").is_err());
}
