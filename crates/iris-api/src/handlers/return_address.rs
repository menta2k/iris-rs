//! What signed return addresses need in DNS (spec 026).

use std::collections::BTreeSet;
use std::net::IpAddr;

use axum::extract::State;
use axum::Json;
use iris_core::entity::{Listener, Vmta};
use iris_core::{DomainResult, Permission, VerpSettings};
use iris_selftest::report::{CheckCategory, CheckResult};
use iris_selftest::spf::is_public;
use iris_selftest::target::CheckTarget;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const SMTP_PORT: i32 = 25;

/// The From domain, if it is for one only, and the bounce domain.
fn domains(verp: &VerpSettings) -> Vec<(Option<&str>, &str)> {
    let default = Some(verp.default_bounce_domain.as_str()).filter(|d| !d.is_empty());
    let mapped = verp
        .domain_map
        .iter()
        .map(|m| (Some(m.from_domain.as_str()), m.bounce_domain.as_str()));
    default
        .map(|d| (None, d))
        .into_iter()
        .chain(mapped)
        .collect()
}

fn mail_hosts(vmtas: &[Vmta]) -> BTreeSet<String> {
    vmtas
        .iter()
        .filter(|v| v.enabled && !v.ehlo_domain.is_empty())
        .map(|v| v.ehlo_domain.trim_end_matches('.').to_lowercase())
        .collect()
}

fn spf(vmtas: &[Vmta]) -> Option<String> {
    let ips: BTreeSet<IpAddr> = vmtas
        .iter()
        .filter(|v| v.enabled)
        .filter_map(|v| v.ip_address.parse().ok())
        .filter(|ip| is_public(*ip))
        .collect();
    let terms: Vec<String> = ips
        .iter()
        .map(|ip| match ip {
            IpAddr::V4(ip) => format!("ip4:{ip}"),
            IpAddr::V6(ip) => format!("ip6:{ip}"),
        })
        .collect();
    (!terms.is_empty()).then(|| format!("v=spf1 {} -all", terms.join(" ")))
}

#[utoipa::path(get, path = "/api/v1/global-settings/return-addresses", responses(
    (status = 200, description = "Whether the saved settings sign return addresses (`enabled`), \
        whether only the configuration file says so (`from_file`), the `problem` if a bounce \
        domain is left out because something else uses it, and the DNS records that \
        each bounce domain needs: `mx` hosts and `spf`"),
    (status = 403, description = "`settings:read` is missing"),
))]
pub async fn return_addresses(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let svc = s.services()?;
    let verp = svc.policy.return_addresses().await?;
    let problem = svc.policy.return_address_problem().await?;
    let vmtas = svc.outbound.list_vmtas().await?;
    let (mx, spf) = (mail_hosts(&vmtas), spf(&vmtas));
    let domains: Vec<Value> = domains(&verp)
        .into_iter()
        .filter(|_| verp.enabled)
        .map(|(from, bounce)| {
            json!({ "from_domain": from, "bounce_domain": bounce, "mx": mx, "spf": spf })
        })
        .collect();
    Ok(Json(json!({ "data": {
        "enabled": verp.enabled,
        "from_file": verp.enabled && verp.key_path.is_empty(),
        "problem": problem,
        "domains": domains,
    } })))
}

/// What the self-test checks. Nothing without signed return addresses.
pub(super) async fn targets(
    svc: &Services,
    listeners: &[Listener],
    egress_ips: &[String],
) -> DomainResult<Vec<CheckTarget>> {
    let verp = svc.policy.return_addresses().await?;
    if !verp.enabled {
        return Ok(vec![]);
    }
    let names: BTreeSet<&str> = domains(&verp).into_iter().map(|(_, d)| d).collect();
    let mut targets: Vec<CheckTarget> = names
        .into_iter()
        .map(|domain| CheckTarget::BounceDomain {
            domain: domain.to_string(),
            egress_ips: egress_ips.to_vec(),
        })
        .collect();
    targets.push(CheckTarget::Known(listener_check(listeners)));
    if let Some(problem) = svc.policy.return_address_problem().await? {
        targets.push(CheckTarget::Known(CheckResult::fail(
            CheckCategory::Dns,
            "bounces",
            "bounce_domain_use",
            Some(problem),
            "Mail that needs this bounce domain is not signed. Change the bounce domain under Operations, Global Settings, or remove the other use.",
        )));
    }
    Ok(targets)
}

/// Other servers deliver bounces to port 25 only.
fn listener_check(listeners: &[Listener]) -> CheckResult {
    let reachable = |l: &&Listener| {
        let local = l.bind.trim_matches(['[', ']']).parse::<IpAddr>();
        l.enabled && l.port == SMTP_PORT && !local.is_ok_and(|ip| ip.is_loopback())
    };
    let (label, name) = ("bounces", "bounce_listener");
    match listeners.iter().find(reachable) {
        Some(l) => CheckResult::pass(
            CheckCategory::Dns,
            label,
            name,
            Some(format!("{} takes mail on {}:{}", l.name, l.bind, l.port)),
        ),
        None => CheckResult::warn(
            CheckCategory::Dns,
            label,
            name,
            Some("no enabled listener on port 25".into()),
            "Bounces come from other servers to port 25. Add a listener there and let the firewall pass it, unless something else forwards port 25 to a listener.",
        ),
    }
}
