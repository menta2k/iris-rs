//! The injection endpoint of GreenArrow Engine, `/api/v1/send.json`, and the one of
//! the Go version, `/api/inject`, which used the same format (spec 035).

mod batch;
mod body;
mod reply;
mod request;

use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method};
use axum::response::Response;

use crate::handlers::injection::{authenticate, shown};
use crate::state::AppState;
use reply::{Dialect, RequestError};
use request::Envelope;

/// Send one or many messages in GreenArrow's format.
#[utoipa::path(post, path = "/api/v1/send.json",
    request_body(content = Object, description = "`username`, `password` and `message` or \
        `messages`, as GreenArrow's HTTP Submission API describes them; optionally compressed \
        with gzip or deflate"),
    responses((status = 200, description = "Always. `success` is 1 or 0, and `result_reason` \
        tells whether trying again makes sense. With `messages`, each has its own result")))]
pub async fn send(State(s): State<AppState>, request: Request) -> Response {
    respond(s, request, Dialect::GreenArrow).await
}

/// The same for clients of the Go version, which look at the HTTP status.
#[utoipa::path(post, path = "/api/inject",
    request_body(content = Object, description = "As for `/api/v1/send.json`"),
    responses(
        (status = 200, description = "`{\"success\":1}`"),
        (status = 400, description = "The request or the message is malformed"),
        (status = 401, description = "Invalid or disabled credential"),
        (status = 502, description = "The mail server is unavailable; try again"),
    ))]
pub async fn inject(State(s): State<AppState>, request: Request) -> Response {
    if request.method() != Method::POST {
        return reply::wrong_method();
    }
    respond(s, request, Dialect::GoVersion).await
}

async fn respond(s: AppState, request: Request, dialect: Dialect) -> Response {
    let (parts, content) = request.into_parts();
    if dialect == Dialect::GreenArrow && !is_json(&parts.headers) {
        let error = RequestError::new("requires content-type of application/json");
        return reply::failure(&error, dialect);
    }
    if !matches!(parts.method, Method::POST | Method::PUT) {
        return reply::failure(&RequestError::new("use POST or PUT"), dialect);
    }
    let (bytes, room) = match body::read(&parts.headers, content).await {
        Ok(read) => read,
        Err(error) => return reply::failure(&error, dialect),
    };
    // It goes on if the client hangs up: otherwise nobody would know which messages
    // were handed over.
    let work = tokio::spawn(async move {
        let _room = room;
        run(&s, &bytes, dialect)
            .await
            .unwrap_or_else(|error| reply::failure(&error, dialect))
    });
    work.await.unwrap_or_else(|e| {
        tracing::error!("injection stopped: {e}");
        reply::failure(&RequestError::internal("internal error"), dialect)
    })
}

fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
}

async fn run(s: &AppState, bytes: &Bytes, dialect: Dialect) -> Result<Response, RequestError> {
    let envelope = Envelope::parse(bytes)?;
    let (username, password) = envelope.login()?;
    let svc = s.services().map_err(RequestError::from)?;
    let credential = authenticate(svc, &username, &password).await.inspect_err(
        |e| tracing::warn!(username = ?shown(&username), "injection refused: {}", e.message),
    )?;
    let order = envelope.order()?;
    let single = order.single;
    let results = batch::run(svc, &credential, (username, password), order).await;
    tracing::info!(
        credential = %credential.username,
        accepted = results.iter().filter(|r| r.is_success()).count(),
        failed = results.iter().filter(|r| !r.is_success()).count(),
        reasons = ?reply::reasons(&results),
        "injection"
    );
    Ok(reply::results(results, single, dialect))
}
