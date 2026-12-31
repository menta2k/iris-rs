//! The `ConfigSnapshot` — the typed, fully-resolved view of active configuration
//! that `iris-policy` renders into a KumoMTA Lua policy deterministically
//! (spec FR-018, research §1/§8). This is the skeleton; domain fields are filled
//! in during US2+ as each config entity lands.
//!
//! Determinism contract: before rendering, every collection here MUST be sorted
//! by a stable key so identical desired-state yields byte-identical output.

use std::collections::BTreeMap;

use crate::entity::{Listener, RoutingRule, Vmta, VmtaGroup};

/// The newest policy/template format version this binary renders. A node running an older
/// binary refuses to render a snapshot it cannot (spec FR-026, research D3). A snapshot is
/// stamped with the format it needs, see [`ConfigSnapshot::needed_format`].
pub const CURRENT_POLICY_FORMAT: u32 = 8;

/// Log records that say how their message was handled (spec 041).
const MESSAGE_FACTS_POLICY_FORMAT: u32 = 7;
/// Spec 042: an inbound route that delivers over LMTP. An older node would send its mail
/// out to the internet instead.
const LMTP_POLICY_FORMAT: u32 = 8;

/// Routing by the domain of the From address, and test messages of a domain that is being
/// set up (spec 038).
const FROM_DOMAIN_POLICY_FORMAT: u32 = 6;

/// Policies of causes, and how long mail is retried (spec 037).
const CAUSES_POLICY_FORMAT: u32 = 5;

/// Mail without a Message-ID gets one (spec 036).
const ADD_MESSAGE_ID_POLICY_FORMAT: u32 = 4;

/// What every binary can render.
const FIRST_POLICY_FORMAT: u32 = 1;
/// The secret for return addresses comes from a file (spec 026). Earlier binaries would
/// ignore that and sign with an empty secret.
const KEY_FILE_POLICY_FORMAT: u32 = 2;

/// Has a default route (spec 027), which earlier versions would ignore.
const DEFAULT_ROUTE_POLICY_FORMAT: u32 = 3;

/// A test message whose token has this SHA-256 and whose From address is of this domain
/// goes through this group although no rule sends it there yet (spec 038). Only the hash
/// is here: the policy and its versions are read by more people than may send the test.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OnboardingRoute {
    pub token_hash: String,
    pub pool: String,
    pub domain: String,
}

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
    /// Valkey/Redis seed URL the generated policy reads the suppression list
    /// from (the same store iris's `SuppressionCache` writes `suppress:<addr>`
    /// keys to). Empty disables the SMTP-time suppression gate (the default).
    #[serde(default)]
    pub suppression_redis_url: String,
    /// Whether [`suppression_redis_url`](Self::suppression_redis_url) addresses
    /// a Redis/Valkey Cluster (kumod bootstraps topology from the seed).
    #[serde(default)]
    pub suppression_redis_cluster: bool,
    /// Spec 004 US1: outbound VERP return-path rewrite + bounce capture. All
    /// fields default empty/off so an unconfigured render stays byte-identical.
    #[serde(default)]
    pub verp: VerpSettings,
    /// Spec 004 US3: mail-event log transport selection. Default (`Http`) keeps
    /// the existing HTTP log hook; `RedisStream` writes records straight to the
    /// shared stream the `log-stream` worker already consumes.
    #[serde(default)]
    pub log_transport: LogTransport,
    /// Spec 004 US2 (SC-003): when true (and clustering + the redis seed are
    /// configured), the generated policy configures distributed Redis throttles so
    /// per-domain / per-source send limits are enforced in aggregate across nodes.
    /// Single-node default (`false`) is unchanged.
    #[serde(default)]
    pub cluster_throttles: bool,
    /// Spec 004 US2 (SC-004): names of egress pools whose source (IP) is pinned
    /// per message by a stable weighted hash of the message id. Empty = no pinning
    /// (default); only pools with ≥2 sources are meaningfully affected.
    #[serde(default)]
    pub pinned_pools: Vec<String>,
    /// Spec 004 US2 (SC-005): per-source connection limit + egress-path timeouts.
    /// All unset = documented defaults; emits nothing extra when fully default.
    #[serde(default)]
    pub path_tuning: EgressPathTuning,
    /// Spec 004 US2 (SC-005): per-destination traffic shaping + IP warmup via
    /// kumod's shaping automation. Disabled (default) renders nothing.
    #[serde(default)]
    pub shaping: ShapingSettings,
    /// Spec 004 US5 (SC-007/SC-008): rspamd scan enrichment — verdict headers and
    /// a streamed result row. Only engages for scanning-on routes; default is inert.
    #[serde(default)]
    pub scan_enrichment: ScanEnrichment,
    /// Spec 012: also ship receptions and failed attempts. Left out of the JSON when
    /// off, so that the revision of existing configurations stays the same.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub record_message_events: bool,
    /// Spec 036: mail without a Message-ID gets one. Left out of the JSON when off, for
    /// the same reason.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add_message_id: bool,
    /// Spec 041: every log record says how its message was submitted, routed and signed.
    /// Left out of the JSON when off, for the same reason.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub record_message_facts: bool,
    /// Spec 027: the VMTA or group for mail that no routing rule matches. Left out of the
    /// JSON when empty, for the same reason.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_route: String,
    /// Spec 037: what the policies of causes need from KumoMTA. Left out of the JSON when
    /// nothing, for the same reason.
    #[serde(default, skip_serializing_if = "CauseSwitches::is_none")]
    pub causes: CauseSwitches,
    /// Spec 037: seconds for which a message is retried. `None`: as long as KumoMTA does
    /// by itself. Left out of the JSON then, for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_retry_secs: Option<u32>,
    /// Spec 038: test messages of domains that are being set up, and the group each goes
    /// through. Left out of the JSON when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub onboarding_tests: Vec<OnboardingRoute>,
}

/// What the policies of causes need from KumoMTA (spec 037).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CauseSwitches {
    /// A policy is on or on watch: failed attempts reach Iris although message details
    /// are not recorded, and a suppressed domain is refused like a suppressed address.
    #[serde(default)]
    pub count_attempts: bool,
    /// A policy is on: mail that waits for a suppressed recipient ends at its next
    /// failed attempt.
    #[serde(default)]
    pub end_waiting: bool,
    /// Mail for a domain that our own lookup finds missing is refused when it arrives.
    #[serde(default)]
    pub refuse_missing_domains: bool,
}

impl CauseSwitches {
    #[must_use]
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

/// Rspamd scan-enrichment settings (spec 004 US5). `add_headers` controls whether
/// the `X-Spam*`/`X-Rspamd-Action` headers are stamped on scanned inbound mail;
/// `result_stream`, when set, receives one JSON result row per scan. Both inert by
/// default, so the default policy is byte-identical.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScanEnrichment {
    #[serde(default)]
    pub add_headers: bool,
    #[serde(default)]
    pub result_stream: String,
}

/// Traffic-shaping automation settings (spec 004 US2). When `enabled`, the policy
/// sets up kumod's shaping helper from the listed shaping files and, when a redis
/// seed is present, publishes/subscribes shaping automation across the cluster.
/// Disabled (default) renders no shaping, so the default policy is byte-identical.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShapingSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Shaping rule files (TOML/JSON/HJSON) kumod loads for base per-site rules +
    /// warmup overrides. At least one is required when enabled (validated upstream).
    #[serde(default)]
    pub files: Vec<String>,
    /// Traffic-shaping-automation daemon URL for `publish`/`subscribe`. Empty =
    /// file-based shaping only (no cross-node automation).
    #[serde(default)]
    pub tsa_url: String,
}

/// Per-source connection limit and egress-path timeouts (spec 004 US2). Every
/// field is optional; an all-default value renders no tuning block, so the default
/// policy stays byte-identical.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EgressPathTuning {
    /// Max simultaneous connections per egress source; `None`/0 = kumod default.
    #[serde(default)]
    pub max_connections_per_source: u32,
    /// Timeout strings (kumod duration syntax, e.g. "60s"); empty = kumod default.
    #[serde(default)]
    pub connect_timeout: String,
    #[serde(default)]
    pub greeting_timeout: String,
    #[serde(default)]
    pub mail_from_timeout: String,
    #[serde(default)]
    pub rcpt_to_timeout: String,
    #[serde(default)]
    pub data_timeout: String,
    #[serde(default)]
    pub idle_timeout: String,
}

impl EgressPathTuning {
    /// True when at least one field is set, i.e. a tuning block should render.
    #[must_use]
    pub fn any_set(&self) -> bool {
        self.max_connections_per_source > 0
            || !self.connect_timeout.is_empty()
            || !self.greeting_timeout.is_empty()
            || !self.mail_from_timeout.is_empty()
            || !self.rcpt_to_timeout.is_empty()
            || !self.data_timeout.is_empty()
            || !self.idle_timeout.is_empty()
    }
}

/// Resolved VERP settings (spec 004 US1). `enabled == false` (the default) emits
/// no VERP code into the policy.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VerpSettings {
    #[serde(default)]
    pub enabled: bool,
    /// Bounce domain used when no per-from-domain mapping matches.
    #[serde(default)]
    pub default_bounce_domain: String,
    /// Per-from-domain → bounce-domain overrides, sorted by `from_domain`.
    #[serde(default)]
    pub domain_map: Vec<BounceDomainMapping>,
    /// Further domains to accept bounces for: return addresses in mail sent
    /// before the default changed still name the earlier one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_domains: Vec<String>,
    /// Hex-char length of the return-path authenticator (clamped 8..=64 at use).
    #[serde(default)]
    pub hmac_len: u8,
    /// Spec 026: the file with the secret of the cluster, on every node. Empty: the secret is
    /// in the environment of KumoMTA. Left out of the JSON then, as earlier binaries do.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_path: String,
}

/// A per-from-domain bounce-domain override (spec 004 US1).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BounceDomainMapping {
    pub from_domain: String,
    pub bounce_domain: String,
}

/// Mail-event log transport (spec 004 US3).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LogTransport {
    /// Existing HTTP log hook (unchanged default behavior).
    #[default]
    Http,
    /// Write records directly to the shared Redis/Valkey stream.
    RedisStream {
        /// Stream name; the `log-stream` worker consumes `iris.mail.events`.
        stream: String,
    },
}

/// The complete set of active configuration the renderer reads. Collections are
/// added per user story; each MUST be kept sorted by a stable key before
/// rendering (see [`ConfigSnapshot::sort`]).
///
/// Spec 003: this is the **cluster-shared** desired state — identical on every
/// node. Per-node scope is carried on the entries themselves (`Listener.node_id`,
/// `Vmta.owner_node`) and resolved per node at render time (spec 008).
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
    // SMTP listener AUTH (FR-006): usernames of the enabled injection credentials a
    // require-auth listener authenticates. Passwords are NEVER in the snapshot — each
    // node materializes them from its own encrypted store to a 0600 env file by index,
    // exactly like webhook signing secrets. Empty (and omitted from the serialized
    // snapshot) unless a listener requires auth, so the default render is unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub smtp_auth_users: Vec<String>,
    /// Spec 016: sources with a limited number of messages per day. Left out of the JSON
    /// when empty, so that the revision of existing configurations stays the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warmups: Vec<WarmupSource>,
    /// Spec 008: the snapshot was assembled by a binary that keeps per-node scope
    /// in the catalog (`Listener.node_id` / `Vmta.owner_node`). Absent on snapshots
    /// published by <= v0.3.0, whose per-node listeners and egress ownership must
    /// still be taken from the node registry until the next publish.
    #[serde(default)]
    pub node_scoped: bool,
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
            smtp_auth_users: Vec::new(),
            warmups: Vec::new(),
            node_scoped: false,
            epoch: 0,
            policy_format: FIRST_POLICY_FORMAT,
        }
    }
}

/// A VMTA that is being warmed up. Its current limit is not here but in Redis, because it
/// changes every day, and a change here has to be applied.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WarmupSource {
    /// Of the VMTA.
    pub id: uuid::Uuid,
    pub name: String,
    /// Another address of the same VMTA begins with its first day.
    pub ip: String,
    /// In force as long as KumoMTA has not been able to read the current limit.
    pub first_day: i32,
}

/// Per-node render input combined with the shared [`ConfigSnapshot`] to produce
/// this node's own policy (spec 003 plane ②, research D2). A node that owns an
/// egress IP binds it directly; for an IP it does not own it emits through the
/// owner node's proxy via [`NodeIdentity::egress_owner_map`] (research D7).
#[derive(Debug, Clone, Default)]
pub struct NodeIdentity {
    pub node_id: String,
    pub hostname: String,
    pub spool_data_path: String,
    pub spool_meta_path: String,
    pub owned_egress_ips: Vec<String>,
    /// For egress IPs this node does NOT own: IP → owning node's proxy `host:port`.
    pub egress_owner_map: BTreeMap<String, String>,
    /// The node takes no new mail (spec 017).
    pub maintenance: bool,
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
    /// Spec 004 US4: when true, a `webhook` route signs each POST with an
    /// HMAC-SHA256 over the body. The secret itself is NEVER in the snapshot or the
    /// rendered policy (both are published cluster-wide); kumod reads it at runtime
    /// from `IRIS_WEBHOOK_SECRET_<route-index>`, which each node materializes from
    /// its encrypted store (FR-032, same discipline as the VERP secret and DKIM).
    #[serde(default)]
    pub webhook_sign: bool,
    /// How `domain` is matched against an inbound recipient: `"address"` compares
    /// the full `user@domain`, `"domain"` (default) compares the domain only.
    /// Address routes take precedence over domain routes (FR-033).
    #[serde(default)]
    pub match_kind: String,
}

impl InboundRouteEntry {
    /// Sort/precedence rank: address-match routes (0) before domain-match (1).
    #[must_use]
    pub fn match_rank(&self) -> u8 {
        if self.match_kind == "address" {
            0
        } else {
            1
        }
    }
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

/// Materializes the secret files a desired-state snapshot references (DKIM private
/// keys, per-route webhook signing secrets) to node-local `0600` files before the
/// policy that references them is installed. An error MUST abort the install so the
/// node never activates a policy whose key files are missing.
///
/// This lives in `iris-core` (not a worker crate) because BOTH config paths need it:
/// the cluster reconcile worker runs materializers per node after adopting a shared
/// snapshot, and the single-node apply path runs them inline before installing to the
/// local kumod. Plaintext secret bytes touch only the materialized file — never the
/// rendered policy, the audit log, or the cluster snapshot.
#[async_trait::async_trait]
pub trait SecretMaterializer: Send + Sync {
    /// Write every secret file the snapshot references. Idempotent: safe to re-run
    /// on each apply/adopt; empty snapshots are a no-op.
    async fn materialize(&self, snapshot: &ConfigSnapshot) -> crate::DomainResult<()>;
}

impl ConfigSnapshot {
    /// The format that a node must know to render this.
    #[must_use]
    pub fn needed_format(&self) -> u32 {
        let by_from = |r: &RoutingRule| r.enabled && r.match_type == "sender_domain";
        let lmtp = |r: &InboundRouteEntry| r.kind == crate::lmtp::KIND;
        if self.inbound_routes.iter().any(lmtp) {
            LMTP_POLICY_FORMAT
        } else if self.global.record_message_facts {
            MESSAGE_FACTS_POLICY_FORMAT
        } else if !self.global.onboarding_tests.is_empty() || self.routing_rules.iter().any(by_from)
        {
            FROM_DOMAIN_POLICY_FORMAT
        } else if !self.global.causes.is_none() || self.global.max_retry_secs.is_some() {
            CAUSES_POLICY_FORMAT
        } else if self.global.add_message_id {
            ADD_MESSAGE_ID_POLICY_FORMAT
        } else if !self.global.default_route.is_empty() {
            DEFAULT_ROUTE_POLICY_FORMAT
        } else if self.global.verp.key_path.is_empty() {
            FIRST_POLICY_FORMAT
        } else {
            KEY_FILE_POLICY_FORMAT
        }
    }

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
        // Spec 007: normalize each listener's allowed-From domains (trim, lowercase,
        // dedupe, sort) so identical logical config renders identical bytes.
        for l in &mut self.listeners {
            for d in &mut l.allowed_from_domains {
                *d = d.trim().to_ascii_lowercase();
            }
            l.allowed_from_domains.retain(|d| !d.is_empty());
            l.allowed_from_domains.sort();
            l.allowed_from_domains.dedup();
        }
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
        // Address-match routes sort before domain-match ones so exact-recipient
        // routes take precedence at delivery time (FR-033); then by match value.
        self.inbound_routes.sort_by(|a, b| {
            a.match_rank()
                .cmp(&b.match_rank())
                .then_with(|| a.domain.cmp(&b.domain))
        });
        self.smtp_auth_users.sort();
        self.smtp_auth_users.dedup();
        self.warmups.sort_by(|a, b| a.name.cmp(&b.name));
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
    fn only_a_key_file_needs_a_newer_format() {
        let mut snap = ConfigSnapshot::default();
        snap.global.verp.enabled = true;
        assert_eq!((snap.policy_format, snap.needed_format()), (1, 1));
        snap.global.verp.key_path = "/keys/k".into();
        assert_eq!(snap.needed_format(), 2);
        snap.global.default_route = "all".into();
        assert_eq!(snap.needed_format(), 3);
        snap.global.add_message_id = true;
        assert_eq!(snap.needed_format(), 4);
        assert!(snap.needed_format() <= CURRENT_POLICY_FORMAT);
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
