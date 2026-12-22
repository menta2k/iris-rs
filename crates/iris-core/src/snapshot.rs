//! The `ConfigSnapshot` — the typed, fully-resolved view of active configuration
//! that `iris-policy` renders into a KumoMTA Lua policy deterministically
//! (spec FR-018, research §1/§8). This is the skeleton; domain fields are filled
//! in during US2+ as each config entity lands.
//!
//! Determinism contract: before rendering, every collection here MUST be sorted
//! by a stable key so identical desired-state yields byte-identical output.

use std::collections::BTreeMap;

use crate::entity::{Listener, RoutingRule, Vmta, VmtaGroup};

/// The current policy/template format version this binary renders. Stamped into
/// a published snapshot so a node running an older binary refuses to render a
/// snapshot it cannot (spec FR-026, research D3). Bump when the rendered policy
/// shape changes in a way older binaries cannot produce.
pub const CURRENT_POLICY_FORMAT: u32 = 1;

/// Resolved global settings that override process-config defaults at render time
/// (spec FR-036). Filled further in US7.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ResolvedGlobalSettings {
    /// Default EHLO/bounce domain; empty falls back to the renderer default.
    pub bounce_domain: String,
    /// When set, the generated policy ships kumod log records to this HTTP
    /// endpoint (a log hook) so they reach iris's ingest pipeline. Empty
    /// disables the log hook (the default).
    pub log_hook_url: String,
    /// Base URL of the rspamd scanner the generated policy calls for inbound
    /// spam scanning (`<url>/checkv2`). Empty disables the rspamd client.
    pub rspamd_url: String,
}

/// The complete set of active configuration the renderer reads. Collections are
/// added per user story; each MUST be kept sorted by a stable key before
/// rendering (see [`ConfigSnapshot::sort`]).
///
/// Spec 003: this is the **cluster-shared** desired state — identical on every
/// node. Node-specific inputs (listeners, which egress IPs a node owns) are NOT
/// here; they come from [`NodeIdentity`] at render time. `listeners` remains for
/// the single-node path until US2 moves it fully node-scoped.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ConfigSnapshot {
    pub global: ResolvedGlobalSettings,
    // Outbound (US2):
    pub listeners: Vec<Listener>,
    pub vmtas: Vec<Vmta>,
    pub vmta_groups: Vec<VmtaGroup>,
    pub routing_rules: Vec<RoutingRule>,
    // Deliverability (US4):
    pub dkim_signers: Vec<DkimSigner>,
    pub tls_policies: Vec<TlsPolicyEntry>,
    // Inbound (US5):
    pub inbound_routes: Vec<InboundRouteEntry>,
    // Cluster propagation (spec 003): the published epoch (== leader term at
    // publish) and the minimum renderer format required to render this snapshot.
    pub epoch: u64,
    pub policy_format: u32,
}

impl Default for ConfigSnapshot {
    fn default() -> Self {
        Self {
            global: ResolvedGlobalSettings::default(),
            listeners: Vec::new(),
            vmtas: Vec::new(),
            vmta_groups: Vec::new(),
            routing_rules: Vec::new(),
            dkim_signers: Vec::new(),
            tls_policies: Vec::new(),
            inbound_routes: Vec::new(),
            epoch: 0,
            policy_format: CURRENT_POLICY_FORMAT,
        }
    }
}

/// Per-node render input combined with the shared [`ConfigSnapshot`] to produce
/// this node's own policy (spec 003 plane ②, research D2). A node that owns an
/// egress IP binds it directly; for an IP it does not own it emits through the
/// owner node's proxy via [`NodeIdentity::egress_owner_map`] (research D7).
#[derive(Debug, Clone, Default)]
pub struct NodeIdentity {
    pub node_id: String,
    pub listeners: Vec<Listener>,
    pub hostname: String,
    pub spool_data_path: String,
    pub spool_meta_path: String,
    pub owned_egress_ips: Vec<String>,
    /// For egress IPs this node does NOT own: IP → owning node's proxy `host:port`.
    pub egress_owner_map: BTreeMap<String, String>,
}

impl NodeIdentity {
    /// True when this node physically owns (binds locally) the given egress IP.
    #[must_use]
    pub fn owns_ip(&self, ip: &str) -> bool {
        self.owned_egress_ips.iter().any(|o| o == ip)
    }
}

/// An inbound route the renderer dispatches on.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct InboundRouteEntry {
    pub domain: String,
    pub kind: String,
    pub destination: String,
    pub spam_scan: String,
}

/// A DKIM signer the renderer emits (key material is deployed to `key_path`).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct DkimSigner {
    pub domain: String,
    pub selector: String,
    pub key_path: String,
}

/// A per-domain outbound TLS policy the renderer honors.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct TlsPolicyEntry {
    pub domain: String,
    pub mode: String,
}

impl ConfigSnapshot {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stable-sort every collection by its natural key so identical desired
    /// state renders to byte-identical output (determinism contract, SC-003).
    /// Returns a new, sorted snapshot (immutable).
    #[must_use]
    pub fn sorted(mut self) -> Self {
        self.listeners.sort_by(|a, b| a.name.cmp(&b.name));
        self.vmtas.sort_by(|a, b| a.name.cmp(&b.name));
        self.vmta_groups.sort_by(|a, b| a.name.cmp(&b.name));
        for g in &mut self.vmta_groups {
            g.members.sort_by(|a, b| a.vmta_name.cmp(&b.vmta_name));
        }
        // Routing rules order by (priority, then stable id) so equal-priority
        // rules render identically regardless of input order.
        self.routing_rules
            .sort_by(|a, b| a.priority.cmp(&b.priority).then(a.id.cmp(&b.id)));
        self.dkim_signers.sort_by(|a, b| a.domain.cmp(&b.domain));
        self.tls_policies.sort_by(|a, b| a.domain.cmp(&b.domain));
        self.inbound_routes.sort_by(|a, b| a.domain.cmp(&b.domain));
        self
    }
}

/// The output of rendering a [`ConfigSnapshot`]: the full Lua policy plus the
/// checksums the apply pipeline and UI rely on (research §8). Produced by
/// `iris-policy`; consumed by `iris-mta`. Shared here so neither depends on the
/// other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPolicy {
    /// The complete Lua policy bytes (deterministic for a given snapshot).
    pub content: String,
    /// SHA-256 of `content`.
    pub checksum: String,
    /// SHA-256 of just the `kumo.on('init')` block (drives reload-vs-restart).
    pub init_checksum: String,
    /// Lint issues found; empty means the policy parsed as valid Lua.
    pub lint_issues: Vec<String>,
}

impl RenderedPolicy {
    /// Whether this policy is safe to apply (parsed as valid Lua).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.lint_issues.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_snapshot_json_round_trips() {
        // Spec 003: the leader serializes the shared snapshot to config_state and
        // every node deserializes it to render — this must be lossless.
        let mut snap = ConfigSnapshot {
            epoch: 42,
            policy_format: 7,
            ..Default::default()
        };
        snap.tls_policies.push(TlsPolicyEntry {
            domain: "example.com".into(),
            mode: "require".into(),
        });
        snap.dkim_signers.push(DkimSigner {
            domain: "example.com".into(),
            selector: "s1".into(),
            key_path: "/etc/keys/example.s1.key".into(),
        });
        let json = serde_json::to_string(&snap).unwrap();
        let back: ConfigSnapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(back.epoch, 42);
        assert_eq!(back.policy_format, 7);
        assert_eq!(back.tls_policies, snap.tls_policies);
        assert_eq!(back.dkim_signers, snap.dkim_signers);
    }

    #[test]
    fn default_policy_format_is_current() {
        assert_eq!(
            ConfigSnapshot::default().policy_format,
            CURRENT_POLICY_FORMAT
        );
    }

    #[test]
    fn node_identity_owns_ip() {
        let n = NodeIdentity {
            owned_egress_ips: vec!["203.0.113.5".into()],
            ..Default::default()
        };
        assert!(n.owns_ip("203.0.113.5"));
        assert!(!n.owns_ip("203.0.113.6"));
    }
}
