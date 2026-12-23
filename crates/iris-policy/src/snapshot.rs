//! ConfigSnapshot assembler (spec FR-018, SC-003): read the active outbound
//! configuration + deliverability settings + resolved global settings and
//! produce a sorted snapshot ready for deterministic rendering.

use iris_core::{
    ConfigSnapshot, DkimRepository, DkimSigner, DomainResult, InboundRepository, InboundRouteEntry,
    OutboundRepository, ResolvedGlobalSettings, TlsPolicyEntry, TlsPolicyRepository,
};

/// Conventional on-disk path for a domain's deployed DKIM private key.
#[must_use]
pub fn dkim_key_path(selector: &str, domain: &str) -> String {
    format!("/opt/kumomta/etc/dkim/{selector}.{domain}.key")
}

/// Assemble a sorted [`ConfigSnapshot`] from the outbound + deliverability
/// repositories.
///
/// # Errors
/// Propagates repository errors.
pub async fn assemble(
    outbound: &dyn OutboundRepository,
    dkim: Option<&dyn DkimRepository>,
    tls: Option<&dyn TlsPolicyRepository>,
    inbound: Option<&dyn InboundRepository>,
    global: ResolvedGlobalSettings,
) -> DomainResult<ConfigSnapshot> {
    let dkim_signers = match dkim {
        Some(repo) => repo
            .signing_material()
            .await?
            .into_iter()
            .map(|(domain, selector, _key)| DkimSigner {
                key_path: dkim_key_path(&selector, &domain),
                domain,
                selector,
            })
            .collect(),
        None => Vec::new(),
    };
    let tls_policies = match tls {
        Some(repo) => repo
            .list()
            .await?
            .into_iter()
            .map(|p| TlsPolicyEntry {
                domain: p.domain,
                mode: p.mode,
            })
            .collect(),
        None => Vec::new(),
    };

    let inbound_routes = match inbound {
        Some(repo) => repo
            .list()
            .await?
            .into_iter()
            .filter(|r| r.enabled)
            .map(|r| InboundRouteEntry {
                domain: r.domain,
                kind: r.kind,
                destination: r.destination,
                spam_scan: r.spam_scan,
                webhook_sign: r.webhook_sign,
                match_kind: if r.match_kind.is_empty() {
                    "domain".into()
                } else {
                    r.match_kind
                },
            })
            .collect(),
        None => Vec::new(),
    };

    let snapshot = ConfigSnapshot {
        global,
        listeners: outbound.list_listeners().await?,
        vmtas: outbound.list_vmtas().await?,
        vmta_groups: outbound.list_vmta_groups().await?,
        routing_rules: outbound.list_routing_rules().await?,
        dkim_signers,
        tls_policies,
        inbound_routes,
        ..ConfigSnapshot::default()
    };
    Ok(snapshot.sorted())
}
