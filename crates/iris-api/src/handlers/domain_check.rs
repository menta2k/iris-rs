//! Domain bounce-readiness check (US4, spec FR-031): verify a domain's MX, SPF,
//! and DKIM DNS records so operators can confirm it is ready to send/receive.

use axum::extract::State;
use axum::Json;
use hickory_resolver::TokioAsyncResolver;
use iris_core::Permission;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct DomainCheckBody {
    pub domain: String,
    /// DKIM selector to check (defaults to "default").
    #[serde(default = "default_selector")]
    pub selector: String,
}
fn default_selector() -> String {
    "default".into()
}

pub async fn domain_check(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DomainCheckBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DkimRead)?;
    // Services must be present (RBAC wiring), even though the check itself is DNS.
    let _ = s.services()?;

    let resolver = TokioAsyncResolver::tokio_from_system_conf()
        .unwrap_or_else(|_| TokioAsyncResolver::tokio(Default::default(), Default::default()));

    // MX
    let mx = resolver.mx_lookup(b.domain.clone()).await;
    let (mx_ok, mx_hosts) = match mx {
        Ok(lookup) => {
            let hosts: Vec<String> = lookup.iter().map(|r| r.exchange().to_string()).collect();
            (!hosts.is_empty(), hosts)
        }
        Err(_) => (false, vec![]),
    };

    // SPF (a TXT record containing v=spf1)
    let txt = resolver.txt_lookup(b.domain.clone()).await;
    let spf_ok = match &txt {
        Ok(lookup) => lookup.iter().any(|r| {
            r.iter()
                .any(|d| String::from_utf8_lossy(d).to_lowercase().contains("v=spf1"))
        }),
        Err(_) => false,
    };

    // DKIM (selector._domainkey TXT with v=DKIM1)
    let dkim_name = format!("{}._domainkey.{}", b.selector, b.domain);
    let dkim = resolver.txt_lookup(dkim_name.clone()).await;
    let dkim_ok = match &dkim {
        Ok(lookup) => lookup.iter().any(|r| {
            r.iter().any(|d| {
                String::from_utf8_lossy(d)
                    .to_lowercase()
                    .contains("v=dkim1")
            })
        }),
        Err(_) => false,
    };

    let ready = mx_ok && spf_ok && dkim_ok;
    Ok(Json(json!({ "data": {
        "domain": b.domain,
        "ready": ready,
        "checks": {
            "mx": { "ok": mx_ok, "hosts": mx_hosts },
            "spf": { "ok": spf_ok },
            "dkim": { "ok": dkim_ok, "selector": b.selector, "name": dkim_name },
        },
    } })))
}
