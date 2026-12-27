//! Spec 020. Compare the served contract with client-owned expectations.
use crate::support::{limited_session, Harness, SESSION_SECRET};
use axum::{body::Body, http::Request};
use serde::Deserialize;
use serde_json::{json, Value};
use tower::ServiceExt;
use utoipa::OpenApi;

#[derive(Debug, Deserialize)]
struct Endpoint {
    method: String,
    path: String,
    permission: String,
    input: String,
    output: String,
    status: u16,
    #[serde(default)]
    paged: bool,
}

fn endpoints() -> Vec<Endpoint> {
    serde_json::from_str(include_str!(
        "../../../../frontend/tests/fixtures/admin-contract.json"
    ))
    .unwrap()
}

fn app() -> axum::Router {
    iris_api::build_router(iris_api::AppState::new(SESSION_SECRET.into(), false))
}

fn fields_match(schema: &Value, fields: &str) -> bool {
    let Some(required) = schema["required"].as_array() else {
        return false;
    };
    fields.split(',').all(|field| {
        let (name, kind) = field.split_once(':').unwrap_or((field, "s"));
        let property = &schema["properties"][name];
        let field_type = &property["type"];
        required.iter().any(|item| item == name)
            && property.is_object()
            && match kind {
                "s" => field_type == "string",
                "?" => field_type == &json!(["string", "null"]),
                "i" => field_type == "integer",
                "b" => field_type == "boolean",
                "n" => field_type == "number",
                "a" => field_type == "array",
                "o" => field_type == "object",
                "j" => true,
                _ => panic!("unknown type {kind}"),
            }
    })
}

fn response_matches(op: &Value, endpoint: &Endpoint) -> bool {
    let response = &op["responses"][endpoint.status.to_string()];
    if !response.is_object() {
        return false;
    }
    if endpoint.output == "-" {
        return response.get("content").is_none();
    }
    let content = &response["content"];
    if endpoint.path == "/events/stream" {
        return fields_match(&content["text/event-stream"]["schema"], &endpoint.output);
    }
    let schema = &content["application/json"]["schema"];
    let key = if endpoint.status >= 400 {
        "error"
    } else {
        "data"
    };
    if !schema["required"]
        .as_array()
        .is_some_and(|r| r.iter().any(|v| v == key))
    {
        return false;
    }
    let body = &schema["properties"][key];
    if endpoint.paged
        && !(fields_match(schema, "meta:o")
            && fields_match(&schema["properties"]["meta"], "page:i,page_size:i,total:i")
            && ["q", "page", "page_size"].iter().all(|&p| {
                op["parameters"].as_array().is_some_and(|params| {
                    params.iter().any(|q| q["in"] == "query" && q["name"] == p)
                })
            }))
    {
        return false;
    }
    if let Some(fields) = endpoint.output.strip_prefix("[]") {
        body["type"] == "array" && fields_match(&body["items"], fields)
    } else {
        fields_match(body, &endpoint.output)
    }
}

fn matches(doc: &Value, endpoint: &Endpoint) -> bool {
    let path = format!("/api/v1{}", endpoint.path);
    let op = &doc["paths"][&path][endpoint.method.to_lowercase()];
    let input = &op["requestBody"]["content"]["application/json"]["schema"];
    op["x-permission"] == endpoint.permission
        && op["security"][0]["session"].is_array()
        && (if endpoint.input == "-" {
            input["required"].as_array().is_none_or(Vec::is_empty)
        } else {
            op["requestBody"]["required"] == true
                && fields_match(input, &endpoint.input)
                && input["required"].as_array().unwrap().len() == endpoint.input.split(',').count()
        })
        && response_matches(op, endpoint)
}

#[tokio::test]
async fn all_admin_operations_are_documented() {
    let req = Request::builder()
        .uri("/openapi.json")
        .body(Body::empty())
        .unwrap();
    let response = app().oneshot(req).await.unwrap();
    assert_eq!(response.status(), 200);
    let body = axum::body::to_bytes(response.into_body(), 1 << 21)
        .await
        .unwrap();
    let doc: Value = serde_json::from_slice(&body).unwrap();
    let cases = endpoints();
    assert_eq!(cases.len(), 33);
    for endpoint in cases {
        assert!(matches(&doc, &endpoint), "contract mismatch {endpoint:?}");
    }
}

#[test]
fn rejects_missing_operation_wrong_method_requiredness_type_and_total() {
    let doc = serde_json::to_value(iris_api::routes::ApiDoc::openapi()).unwrap();
    let cases = endpoints();
    let case = |method: &str| {
        cases
            .iter()
            .find(|e| e.path == "/users" && e.method == method)
            .unwrap()
    };
    let mut changed = doc.clone();
    let users = &mut changed["paths"]["/api/v1/users"];
    users["post"]["requestBody"]["content"]["application/json"]["schema"]["required"] =
        json!(["email"]);
    assert!(!matches(&changed, case("POST")));

    let mut changed = doc.clone();
    changed["paths"]["/api/v1/users"]["post"] = Value::Null;
    assert!(!matches(&changed, case("POST")));

    let mut changed = doc.clone();
    let fields = |doc: &mut Value, omit_total: bool| {
        let response = &mut doc["paths"]["/api/v1/users"]["get"]["responses"]["200"];
        let properties = &mut response["content"]["application/json"]["schema"]["properties"];
        if omit_total {
            properties["meta"]["properties"]["total"] = Value::Null;
        } else {
            properties["data"]["items"]["properties"]["enabled"]["type"] = json!("string");
        }
    };
    fields(&mut changed, false);
    assert!(!matches(&changed, case("GET")));
    let mut changed = doc.clone();
    fields(&mut changed, true);
    assert!(!matches(&changed, case("GET")));
    let mut wrong = endpoints().remove(0);
    wrong.method = "DELETE".into();
    assert!(!matches(&doc, &wrong));
}

fn input_for(endpoint: &Endpoint) -> Value {
    let mut body = json!({});
    if endpoint.input != "-" {
        for field in endpoint.input.split(',') {
            let (name, kind) = field.split_once(':').unwrap_or((field, "s"));
            body[name] = if kind == "b" {
                json!(true)
            } else {
                json!("admin-fixture@example.test")
            };
        }
    }
    body
}

async fn send(endpoint: &Endpoint, token: Option<&str>, body: Value) -> axum::response::Response {
    let url = format!(
        "/api/v1{}",
        endpoint
            .path
            .replace("{id}", "00000000-0000-0000-0000-000000000001")
    );
    let mut req = Request::builder()
        .method(endpoint.method.as_str())
        .uri(url)
        .header("content-type", "application/json");
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    app()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn real_router_requires_sessions_and_permissions() {
    let limited = limited_session(&[]);
    for endpoint in endpoints() {
        let body = input_for(&endpoint);
        let response = send(&endpoint, None, body.clone()).await;
        assert_eq!(response.status(), 401, "{endpoint:?}");
        if endpoint.permission == "session" || endpoint.path == "/events/stream" {
            // The stream's connection policy is exercised separately, without reading an endless body.
            continue;
        }
        let denied = send(&endpoint, Some(&limited), body.clone()).await;
        assert_eq!(denied.status(), 403, "{endpoint:?}");
        let bytes = axum::body::to_bytes(denied.into_body(), 4096)
            .await
            .unwrap();
        let error: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(error["error"]["code"], "PERMISSION_DENIED");
        let allowed = limited_session(&[&endpoint.permission]);
        let response = send(&endpoint, Some(&allowed), body).await;
        assert_ne!(response.status(), 403, "wrong permission {endpoint:?}");
    }
}

#[tokio::test]
async fn real_requests_cannot_omit_required_inputs() {
    let owner = limited_session(&["*"]);
    for endpoint in endpoints().into_iter().filter(|e| e.input != "-") {
        let body = input_for(&endpoint);
        for key in body.as_object().unwrap().keys() {
            let mut missing = body.clone();
            missing.as_object_mut().unwrap().remove(key);
            let response = send(&endpoint, Some(&owner), missing).await;
            assert!(
                matches!(response.status().as_u16(), 400 | 422),
                "{endpoint:?} accepted missing {key}"
            );
        }
    }
}

#[tokio::test]
async fn credential_creation_has_a_redacted_audit_entry() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let password = "redaction-sentinel";
    let create = json!({"name":"audit","username":"fixture","password":password});
    let (status, response) = h
        .request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&owner),
            Some(create),
        )
        .await;
    assert_eq!(status, 201);
    assert!(!response.to_string().contains(password));
    h.assert_audit(&owner, "injection_credential.create", true, &[password])
        .await;
}

#[test]
fn actual_rows_must_match_documented_types_and_required_fields() {
    let schema = json!({"type":"object","required":["id","detail"],"properties":{
        "id":{"type":"string"},"detail":{"type":["string","null"]}
    }});
    assert!(crate::support::matches_schema(
        &schema,
        &json!({"id":"a","detail":null})
    ));
    assert!(!crate::support::matches_schema(&schema, &json!({"id":"a"})));
    assert!(!crate::support::matches_schema(
        &schema,
        &json!({"id":true,"detail":null})
    ));
}
