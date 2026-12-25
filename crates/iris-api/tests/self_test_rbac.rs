//! Spec 006 (T021/T032): RBAC gate on POST /tools/self-test, driven DB-free through the real
//! handler + extractor. The permission check runs before any config/DNS work, so 401/403 are
//! deterministic without Postgres or the network. The healthy-report envelope is covered by the
//! DB-backed contract suite (empty config → no network).

use axum::routing::post;
use axum::Router;
use iris_api::AppState;

fn app(dev_bypass: bool) -> Router {
    let state = AppState::new("test-secret".into(), dev_bypass);
    Router::new()
        .route(
            "/tools/self-test",
            post(iris_api::handlers::self_test::self_test),
        )
        .with_state(state)
}

async fn status_of(app: Router, auth_header: Option<&str>) -> u16 {
    use tower::ServiceExt;
    let mut req = axum::http::Request::builder()
        .method("POST")
        .uri("/tools/self-test");
    if let Some(h) = auth_header {
        req = req.header(axum::http::header::AUTHORIZATION, h);
    }
    let resp = app
        .oneshot(req.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    resp.status().as_u16()
}

#[tokio::test]
async fn no_session_is_unauthorized() {
    assert_eq!(status_of(app(false), None).await, 401);
}

#[tokio::test]
async fn session_without_tools_read_is_forbidden() {
    use iris_auth::{issue, SessionClaims};
    use std::time::Duration;

    let claims = SessionClaims::new(
        "u1",
        "viewer@example.com",
        vec!["custom".into()],
        vec!["mail:read".into()], // lacks tools:read
        true,
        Duration::from_secs(300),
    );
    let token = issue("test-secret", &claims).unwrap();
    assert_eq!(
        status_of(app(false), Some(&format!("Bearer {token}"))).await,
        403
    );
}

#[tokio::test]
async fn session_with_tools_read_passes_rbac() {
    use iris_auth::{issue, SessionClaims};
    use std::time::Duration;

    let claims = SessionClaims::new(
        "u2",
        "op@example.com",
        vec!["operator".into()],
        vec!["tools:read".into()],
        true,
        Duration::from_secs(300),
    );
    let token = issue("test-secret", &claims).unwrap();
    // RBAC passes; this app has no services wired, so the handler then fails past the gate
    // (not 401/403). We only assert the permission gate let it through.
    let status = status_of(app(false), Some(&format!("Bearer {token}"))).await;
    assert!(
        status != 401 && status != 403,
        "tools:read must pass the RBAC gate, got {status}"
    );
}
