//! T026b — RBAC/dev_bypass behavior and error mapping, driven through a tiny
//! axum app using the real extractor and AppState.

use axum::routing::get;
use axum::Router;
use iris_api::{ApiError, AppState, AuthUser};
use iris_core::Permission;

// A protected handler that requires vmta:write.
async fn protected(user: AuthUser) -> Result<&'static str, ApiError> {
    user.require(Permission::VmtaWrite)?;
    Ok("ok")
}

fn app(dev_bypass: bool) -> Router {
    let state = AppState::new("test-secret".into(), dev_bypass);
    Router::new()
        .route("/protected", get(protected))
        .with_state(state)
}

async fn status_of(app: Router, auth_header: Option<&str>) -> u16 {
    use tower::ServiceExt;
    let mut req = axum::http::Request::builder().uri("/protected");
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
async fn no_session_is_unauthorized_by_default() {
    // dev_bypass OFF (the default) → missing session → 401.
    assert_eq!(status_of(app(false), None).await, 401);
}

#[tokio::test]
async fn garbage_token_is_unauthorized() {
    assert_eq!(
        status_of(app(false), Some("Bearer not-a-real-token")).await,
        401
    );
}

#[tokio::test]
async fn dev_bypass_grants_owner() {
    // dev_bypass ON → synthetic owner satisfies vmta:write → 200.
    assert_eq!(status_of(app(true), None).await, 200);
}

#[tokio::test]
async fn valid_session_without_permission_is_forbidden() {
    use iris_auth::{issue, SessionClaims};
    use std::time::Duration;

    let claims = SessionClaims::new(
        "u1",
        "viewer@example.com",
        vec!["viewer".into()],
        vec!["mail:read".into()], // lacks vmta:write
        true,
        Duration::from_secs(300),
    );
    let token = issue("test-secret", &claims).unwrap();
    let header = format!("Bearer {token}");
    assert_eq!(status_of(app(false), Some(&header)).await, 403);
}

#[tokio::test]
async fn valid_session_with_permission_succeeds() {
    use iris_auth::{issue, SessionClaims};
    use std::time::Duration;

    let claims = SessionClaims::new(
        "u2",
        "op@example.com",
        vec!["operator".into()],
        vec!["vmta:write".into()],
        true,
        Duration::from_secs(300),
    );
    let token = issue("test-secret", &claims).unwrap();
    let header = format!("Bearer {token}");
    assert_eq!(status_of(app(false), Some(&header)).await, 200);
}
