//! ConfigSnapshot assembler (spec FR-018, SC-003): read the active outbound
//! configuration + deliverability settings + resolved global settings and
//! produce a sorted snapshot ready for deterministic rendering.

use iris_core::{
    ConfigSnapshot, DkimRepository, DkimSigner, DomainResult, InboundRepository, InboundRouteEntry,
    InjectionRepository, OutboundRepository, ResolvedGlobalSettings, TlsPolicyEntry,
    TlsPolicyRepository,
};

/// Conventional on-disk path for a domain's deployed DKIM private key. The base directory
/// defaults to `/opt/kumomta/etc/dkim` (correct when iris and kumod share a host) and is
/// overridable via `IRIS_DKIM_KEY_DIR` for containerized deployments where the key must be
/// materialized onto a volume both iris and kumod mount.
#[must_use]
pub fn dkim_key_path(selector: &str, domain: &str) -> String {
    let dir = std::env::var("IRIS_DKIM_KEY_DIR")
        .ok()
        .map(|d| d.trim_end_matches('/').to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/opt/kumomta/etc/dkim".to_string());
    format!("{dir}/{selector}.{domain}.key")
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
    injection: Option<&dyn InjectionRepository>,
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

    let listeners = outbound.list_listeners().await?;

    // SMTP AUTH (FR-006): only when a listener actually requires auth do we expose
    // the set of credential usernames kumod should accept. Passwords never enter the
    // snapshot — only usernames, and only when needed — so the default render (no
    // require-auth listener) is byte-identical.
    let smtp_auth_users = match injection {
        Some(repo) if listeners.iter().any(|l| l.require_auth) => repo
            .list()
            .await?
            .into_iter()
            .filter(|c| c.enabled)
            .map(|c| c.username)
            .collect(),
        _ => Vec::new(),
    };

    let snapshot = ConfigSnapshot {
        global,
        listeners,
        vmtas: outbound.list_vmtas().await?,
        vmta_groups: outbound.list_vmta_groups().await?,
        routing_rules: outbound.list_routing_rules().await?,
        dkim_signers,
        tls_policies,
        inbound_routes,
        smtp_auth_users,
        node_scoped: true,
        ..ConfigSnapshot::default()
    };
    Ok(snapshot.sorted())
}
