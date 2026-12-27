//! Blocklist lookups (spec 010 FR-004, research D3). A list that cannot be asked
//! is reported as unknown, never as "not listed".

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::State;
use axum::Json;
use futures::future::join_all;
use hickory_resolver::error::ResolveErrorKind;
use hickory_resolver::proto::op::ResponseCode;
use hickory_resolver::TokioAsyncResolver;
use iris_core::{DomainError, DomainResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

const LOOKUP_TIMEOUT: Duration = Duration::from_secs(8);

/// Resolves a name to IPv4 addresses.
#[async_trait]
pub trait AddressLookup: Send + Sync {
    /// Empty if the name does not exist.
    ///
    /// # Errors
    /// If there is no answer.
    async fn addresses(&self, name: &str) -> DomainResult<Vec<IpAddr>>;
}

/// Asks the DNS servers of this machine.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDns;

#[async_trait]
impl AddressLookup for SystemDns {
    async fn addresses(&self, name: &str) -> DomainResult<Vec<IpAddr>> {
        let resolver = TokioAsyncResolver::tokio_from_system_conf()
            .map_err(|e| DomainError::dependency(format!("no DNS configuration: {e}")))?;
        // The dot keeps the search domains of this machine out of it.
        match resolver.ipv4_lookup(format!("{name}.")).await {
            Ok(found) => Ok(found.iter().map(|a| IpAddr::V4(a.0)).collect()),
            Err(e) => match e.kind() {
                ResolveErrorKind::NoRecordsFound {
                    response_code: ResponseCode::NXDomain | ResponseCode::NoError,
                    ..
                } => Ok(vec![]),
                _ => Err(DomainError::dependency(format!("DNS lookup failed: {e}"))),
            },
        }
    }
}

/// The configured blocklists.
#[derive(Clone)]
pub struct Blocklists {
    zones: Vec<String>,
    dns: Arc<dyn AddressLookup>,
}

impl std::fmt::Debug for Blocklists {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Blocklists").field(&self.zones).finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Listing {
    Listed,
    NotListed,
    Unknown,
}

#[derive(Debug, Serialize)]
struct ListResult {
    zone: String,
    result: Listing,
    detail: String,
}

impl Blocklists {
    #[must_use]
    pub fn new(zones: Vec<String>, dns: Arc<dyn AddressLookup>) -> Self {
        Self { zones, dns }
    }

    async fn check(&self, ip: IpAddr) -> Vec<ListResult> {
        let name = &reversed(ip);
        join_all(self.zones.iter().map(|zone| async move {
            let query = format!("{name}.{zone}");
            let answer = tokio::time::timeout(LOOKUP_TIMEOUT, self.dns.addresses(&query))
                .await
                .unwrap_or_else(|_| Err(DomainError::dependency("DNS lookup timed out")));
            let (result, detail) = interpret(answer);
            ListResult {
                zone: zone.clone(),
                result,
                detail,
            }
        }))
        .await
    }
}

/// `127.0.0.2` as `2.0.0.127`; an IPv6 address as its reversed hex digits.
fn reversed(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, d] = v4.octets();
            format!("{d}.{c}.{b}.{a}")
        }
        IpAddr::V6(v6) => {
            let digits = format!("{:032x}", u128::from(v6));
            let reversed: Vec<_> = digits.chars().rev().map(String::from).collect();
            reversed.join(".")
        }
    }
}

fn interpret(answer: DomainResult<Vec<IpAddr>>) -> (Listing, String) {
    let addresses = match answer {
        Err(e) => return (Listing::Unknown, e.message),
        Ok(a) if a.is_empty() => return (Listing::NotListed, String::new()),
        Ok(a) => a,
    };
    let codes: Vec<_> = addresses.iter().map(ToString::to_string).collect();
    let codes = codes.join(", ");
    // Lists answer 127.0.0.0/8, and 127.255.255.x if they refuse to answer.
    if codes.contains("127.255.255.") {
        let hint = "the list refuses this DNS server; use one that is not public";
        (Listing::Unknown, format!("{hint} ({codes})"))
    } else if addresses.iter().all(IpAddr::is_loopback) {
        (Listing::Listed, codes)
    } else {
        (Listing::Unknown, format!("unexpected answer {codes}"))
    }
}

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
