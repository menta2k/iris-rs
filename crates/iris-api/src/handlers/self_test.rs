//! Tools → Self Test (spec 006): run a system-wide deliverability/DNS/TLS health sweep over the
//! CURRENT configuration and return one aggregated report. Read-only; changes nothing.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use iris_core::Permission;
use iris_selftest::live::{LiveDns, LiveTls};
use iris_selftest::target::{CheckTarget, SelfTestOptions, TlsEndpointKind};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

/// POST /tools/self-test — enumerate the active config and run every check concurrently.
pub async fn self_test(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ToolsRead)?;
    let svc = s.services()?;

    // Enumerate the active configuration into check targets. The engine owns all network I/O.
    let vmtas = svc.outbound.list_vmtas().await?;
    let dkim_domains = svc.dkim.list().await?;
    let listeners = svc.outbound.list_listeners().await?;
    let tls_policies = svc.tls.list().await?;

    let egress_ips: Vec<String> = vmtas
        .iter()
        .filter(|v| v.enabled)
        .map(|v| v.ip_address.clone())
        .collect();

    let mut targets: Vec<CheckTarget> = Vec::new();

    // VMTAs → DNS checks (EHLO A, egress PTR, FCrDNS, MX).
    for v in vmtas.iter().filter(|v| v.enabled) {
        targets.push(CheckTarget::Vmta {
            ehlo_hostname: v.ehlo_domain.clone(),
            egress_ip: v.ip_address.clone(),
        });
    }

    // Enabled DKIM domains → DKIM checks; their domains are also the SPF sending domains.
    let mut sending_domains: BTreeSet<String> = BTreeSet::new();
    for d in dkim_domains.iter().filter(|d| d.enabled) {
        targets.push(CheckTarget::DkimDomain {
            domain: d.domain.clone(),
            selector: d.selector.clone(),
            configured_public_key: d.public_key.clone(),
        });
        sending_domains.insert(d.domain.clone());
    }
    for domain in sending_domains {
        targets.push(CheckTarget::Dmarc {
            domain: domain.clone(),
        });
        targets.push(CheckTarget::SendingDomain {
            domain,
            egress_ips: egress_ips.clone(),
        });
    }

    // Listeners offering STARTTLS → on-disk certificate checks.
    for l in listeners.iter().filter(|l| l.enabled && l.tls_enabled) {
        if l.tls_cert_path.is_empty() {
            continue;
        }
        targets.push(CheckTarget::TlsEndpoint {
            kind: TlsEndpointKind::ListenerCert,
            hostname: l.hostname.clone(),
            cert_path: Some(l.tls_cert_path.clone()),
            target_domain: None,
        });
    }

    // Per-domain egress TLS policies that REQUIRE TLS → live endpoint checks.
    for p in tls_policies.iter().filter(|p| p.mode == "require") {
        targets.push(CheckTarget::TlsEndpoint {
            kind: TlsEndpointKind::EgressRequire,
            hostname: p.domain.clone(),
            cert_path: None,
            target_domain: Some(p.domain.clone()),
        });
    }

    // Where bounces come back to (spec 026).
    targets.extend(super::return_address::targets(svc, &listeners, &egress_ips).await?);

    // Whether mail that no routing rule matches uses a VMTA (spec 027).
    let route = super::default_route::check(svc, !egress_ips.is_empty()).await?;
    targets.extend(route.map(CheckTarget::Known));

    // How the nodes reach each other's addresses: only they can tell (spec 021).
    let routes = super::proxy_routes::checks(svc).await?;
    targets.extend(routes.into_iter().map(CheckTarget::Known));

    // Whether KumoMTA works there: also only they can tell (spec 022).
    let nodes = super::node_services::checks(svc).await?;
    targets.extend(nodes.into_iter().map(CheckTarget::Known));

    // The spare copy of the database (spec 032).
    let database = super::database::checks(svc);
    targets.extend(database.into_iter().map(CheckTarget::Known));

    // Whether Valkey would survive the loss of a node (spec 034).
    let valkey = super::valkey::checks(svc);
    targets.extend(valkey.into_iter().map(CheckTarget::Known));

    // Whether the mailbox servers of LMTP routes answer this node (spec 042).
    // They name routes, so only for someone who may read those.
    if u.require(Permission::WebhookRead).is_ok() {
        let mailboxes = super::inbound::checks(svc).await?;
        targets.extend(mailboxes.into_iter().map(CheckTarget::Known));
    }

    // Where other systems can hand in mail (spec 035).
    targets.extend(super::injection::check(svc).map(CheckTarget::Known));

    // A stored value was validated when it was saved.
    let chosen = svc.global_settings.get().await?.check_dns_servers;
    let dns_servers = iris_core::dns_servers::parse_dns_servers(&chosen)?;

    let report = iris_selftest::run(
        targets,
        SelfTestOptions::default(),
        Arc::new(LiveDns::with_servers(&dns_servers)),
        Arc::new(LiveTls::new()),
    )
    .await;

    let dns_servers: Vec<String> = dns_servers.iter().map(ToString::to_string).collect();
    Ok(Json(json!({ "data": report, "dns_servers": dns_servers })))
}
