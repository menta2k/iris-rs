//! Blocklist lookups on request. See [`iris_selftest::blocklist`].

use std::net::IpAddr;

use axum::extract::State;
use axum::Json;
use iris_core::{DomainError, Permission};
use iris_selftest::blocklist::Listing;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct RblBody {
    pub ip: String,
}

/// Ask all configured blocklists about an address.
#[utoipa::path(post, path = "/api/v1/tools/rbl-check",
    request_body(content = Object, description = "`ip`"),
    responses(
        (status = 200, description = "`listed` is null if no list says listed and at least one is \
            unknown; `lists` has `zone`, `result` (`listed`, `not_listed` or `unknown`) and `detail`"),
        (status = 400, description = "Not an IP address"),
        (status = 403, description = "`dashboard:read` is missing"),
    ))]
pub async fn check(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RblBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let ip: IpAddr =
        b.ip.trim()
            .parse()
            .map_err(|_| DomainError::validation("invalid IP address"))?;
    let lists = s.services()?.blocklists.check(ip).await;
    let any = |wanted: Listing| lists.iter().any(|l| l.result == wanted);
    let listed = if any(Listing::Listed) {
        Some(true)
    } else if any(Listing::Unknown) || lists.is_empty() {
        None
    } else {
        Some(false)
    };
    Ok(Json(json!({ "data": {
        "ip": ip.to_string(), "listed": listed, "lists": lists,
    } })))
}
