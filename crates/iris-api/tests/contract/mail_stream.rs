use crate::support::{limited_session, SESSION_SECRET};
use axum::{body::Body, http::Request};
use futures::StreamExt;
use tower::ServiceExt;

#[tokio::test]
async fn mail_feed_requires_permission_and_delivers_events() {
    let state = iris_api::AppState::new(SESSION_SECRET.into(), false);
    let app = iris_api::build_router(state.clone());
    let subscribe = |token: String| {
        let request = Request::get("/api/v1/events/stream")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        app.clone().oneshot(request)
    };
    assert_eq!(subscribe(String::new()).await.unwrap().status(), 401);
    assert_eq!(
        subscribe(limited_session(&["user:read"]))
            .await
            .unwrap()
            .status(),
        403
    );
    let res = subscribe(limited_session(&["mail:read"])).await.unwrap();
    assert_eq!(res.status(), 200);
    let mut stream = res.into_body().into_data_stream();
    let ready = stream.next().await.unwrap().unwrap();
    assert!(std::str::from_utf8(&ready).unwrap().starts_with(':'));
    state.publish_event("service-control:reload");
    state.publish_event(r#"{"topic":"mail"}"#);
    let data = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(std::str::from_utf8(&data)
        .unwrap()
        .contains(r#""topic":"mail""#));
}
