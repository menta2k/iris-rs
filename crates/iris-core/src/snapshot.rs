//! The `ConfigSnapshot` — the typed, fully-resolved view of active configuration
//! that `iris-policy` renders into a KumoMTA Lua policy deterministically
//! (spec FR-018, research §1/§8). This is the skeleton; domain fields are filled
//! in during US2+ as each config entity lands.
//!
//! Determinism contract: before rendering, every collection here MUST be sorted
//! by a stable key so identical desired-state yields byte-identical output.

use crate::entity::{Listener, RoutingRule, Vmta, VmtaGroup};

/// Resolved global settings that override process-config defaults at render time
/// (spec FR-036). Filled further in US7.
#[derive(Debug, Clone, Default, serde::Serialize)]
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
#[derive(Debug, Clone, Default)]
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
}

/// An inbound route the renderer dispatches on.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct InboundRouteEntry {
    pub domain: String,
    pub kind: String,
    pub destination: String,
    pub spam_scan: String,
}

/// A DKIM signer the renderer emits (key material is deployed to `key_path`).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct DkimSigner {
    pub domain: String,
    pub selector: String,
    pub key_path: String,
}

/// A per-domain outbound TLS policy the renderer honors.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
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
