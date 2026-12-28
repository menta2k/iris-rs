//! ConfigSnapshot assembler (spec FR-018, SC-003): turns the saved configuration and
//! the resolved global settings into a sorted snapshot for deterministic rendering.

use iris_core::{
    ConfigCatalog, ConfigSnapshot, DkimSigner, InboundRouteEntry, ResolvedGlobalSettings,
};

/// Conventional on-disk path for a domain's deployed DKIM private key. The base directory
/// defaults to `/opt/kumomta/etc/dkim` (correct when iris and kumod share a host) and is
/// overridable via `IRIS_DKIM_KEY_DIR` for containerized deployments where the key must be
/// materialized onto a volume both iris and kumod mount.
#[must_use]
pub fn dkim_key_path(selector: &str, domain: &str) -> String {
    format!("{}/{selector}.{domain}.key", key_folder())
}

/// Where Iris writes keys and KumoMTA reads them.
pub(crate) fn key_folder() -> String {
    std::env::var("IRIS_DKIM_KEY_DIR")
        .ok()
        .map(|d| d.trim_end_matches('/').to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/opt/kumomta/etc/dkim".to_string())
}

/// The snapshot of `catalog`. Disabled signers, routes and users are left out.
#[must_use]
pub fn assemble(catalog: &ConfigCatalog, global: ResolvedGlobalSettings) -> ConfigSnapshot {
    let dkim_signers = catalog
        .dkim
        .iter()
        .filter(|d| d.enabled)
        .map(|d| DkimSigner {
            key_path: dkim_key_path(&d.selector, &d.domain),
            domain: d.domain.clone(),
            selector: d.selector.clone(),
        })
        .collect();
    let inbound_routes = catalog
        .inbound_routes
        .iter()
        .filter(|r| r.enabled)
        .map(|r| InboundRouteEntry {
            match_kind: if r.route.match_kind.is_empty() {
                "domain".into()
            } else {
                r.route.match_kind.clone()
            },
            ..r.route.clone()
        })
        .collect();
    // SMTP AUTH (FR-006): only when a listener actually requires auth do we expose
    // the set of credential usernames kumod should accept. Passwords never enter the
    // snapshot, so the default render (no require-auth listener) is byte-identical.
    let auth = catalog.listeners.iter().any(|l| l.require_auth);
    let smtp_auth_users = catalog
        .credentials
        .iter()
        .filter(|c| auth && c.enabled)
        .map(|c| c.username.clone())
        .collect();
    // Traffic shaping decides about limits itself.
    let warmups = if global.shaping.enabled {
        vec![]
    } else {
        catalog.warmups.clone()
    };
    ConfigSnapshot {
        warmups,
        global,
        listeners: catalog.listeners.clone(),
        vmtas: catalog.vmtas.clone(),
        vmta_groups: catalog.vmta_groups.clone(),
        routing_rules: catalog.routing_rules.clone(),
        dkim_signers,
        tls_policies: catalog.tls_policies.clone(),
        inbound_routes,
        smtp_auth_users,
        node_scoped: true,
        ..ConfigSnapshot::default()
    }
    .sorted()
}
