//! Outbound configuration domain entities (US2). These are the typed, storage-
//! and transport-agnostic shapes shared by the repositories (`iris-db`), the
//! policy renderer (`iris-policy`), and the API handlers (`iris-api`).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A cluster node's registered identity + convergence state (spec 003, plane ②;
/// data-model `cluster_nodes`). Self-declared facts (`listeners`, `hostname`,
/// `spool_*`, `owned_egress_ips`, `proxy_endpoint`) are written via leader-
/// validated registration; `status`/`adopted_*` are written by the node itself
/// as its reconcile result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClusterNode {
    pub node_id: String,
    pub status: String, // active | catching_up | conflict | down
    pub listeners: Vec<Listener>,
    pub hostname: String,
    pub spool_data_path: String,
    pub spool_meta_path: String,
    pub owned_egress_ips: Vec<String>,
    pub proxy_endpoint: Option<String>,
    pub adopted_epoch: i64,
    pub adopted_checksum: String,
    pub policy_format_supported: i32,
    pub last_seen: chrono::DateTime<chrono::Utc>,
    /// Set while the node takes no new mail (spec 017).
    pub maintenance: Option<crate::deployment::Maintenance>,
}

/// The self-declared facts a node proposes to the leader at registration (spec
/// 003 FR-012). Intentionally carries NO operator intent (pool membership,
/// routing) — those live only in the shared snapshot (FR-016).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRegistration {
    pub node_id: String,
    pub listeners: Vec<Listener>,
    pub hostname: String,
    pub spool_data_path: String,
    pub spool_meta_path: String,
    pub owned_egress_ips: Vec<String>,
    pub proxy_endpoint: Option<String>,
    pub policy_format_supported: i32,
}

/// A listener (inbound-MX or submission) — init-block-affecting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listener {
    pub id: Uuid,
    pub name: String,
    pub kind: String, // "inbound-mx" | "submission"
    pub bind: String,
    pub port: i32,
    /// EHLO/MX hostname this listener announces (rendered as `hostname`).
    pub hostname: String,
    pub relay_allowlist: Vec<String>,
    /// When set, the listener offers STARTTLS using the cert/key below.
    pub tls_enabled: bool,
    pub tls_cert_path: String,
    pub tls_key_path: String,
    /// Require SMTP AUTH on this listener (submission).
    pub require_auth: bool,
    /// Max accepted message size in bytes; 0 means no explicit cap.
    pub max_message_size: i64,
    /// Spec 007: authorized header `From:` domains for authenticated submissions
    /// on this (submission) listener. Empty means no restriction — the rendered
    /// policy is byte-identical to before the guardrail existed. Stored and
    /// compared lowercase; normalized (trim/lowercase/dedupe/sort) at snapshot time.
    #[serde(default)]
    pub allowed_from_domains: Vec<String>,
    /// Spec 008 (per-node scope): `None` = shared/all-nodes (rendered on every
    /// node); `Some(node_id)` = rendered only on that cluster node, in addition
    /// to the all-nodes listeners. Empty/None keeps the pre-feature behavior.
    #[serde(default)]
    pub node_id: Option<String>,
    pub enabled: bool,
}

/// A virtual MTA: an egress IP + EHLO identity + TLS mode, optionally egressing
/// through a kumo-proxy (SOCKS5) on another cluster node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vmta {
    pub id: Uuid,
    pub name: String,
    pub ip_address: String,
    pub ehlo_domain: String,
    pub tls_mode: String,
    pub egress_identity: Option<String>,
    /// When set, this VMTA egresses via the named kumo-proxy SOCKS5 server
    /// (`host:port`), binding `ip_address` on the proxy host rather than locally.
    /// This is how the cluster distributes/shares egress IPs across nodes.
    pub proxy_server: Option<String>,
    /// Spec 008 (per-node scope): the cluster node that physically owns/binds
    /// this egress IP. `None` = unmanaged (unchanged behavior). When set, the
    /// owner binds the IP directly and every other node reaches it through the
    /// owner's kumo-proxy — so `proxy_server` is derived per node at render time
    /// rather than configured by hand. Replaces the registry `owned_egress_ips`.
    #[serde(default)]
    pub owner_node: Option<String>,
    pub enabled: bool,
}

/// A weighted egress pool member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmtaGroupMember {
    pub vmta_id: Uuid,
    pub vmta_name: String,
    pub weight: i32,
}

/// A VMTA group (egress pool).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmtaGroup {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    pub members: Vec<VmtaGroupMember>,
}

/// A routing rule: classify into a mailclass + pin an egress pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingRule {
    pub id: Uuid,
    /// Empty for rules from before names existed, see [`RoutingRule::label`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub priority: i32,
    /// What the rule matches on: `recipient_domain` | `recipient_email` |
    /// `sender_ip` | `mailclass` | `sender_domain`. Empty means "infer from the populated legacy
    /// column" (back-compat for rows created before match types existed).
    pub match_type: String,
    pub match_header: Option<String>,
    pub match_conditions: Value,
    pub match_recipient: Option<String>,
    pub match_sender_ip: Option<String>,
    /// The domain of the From address, for `sender_domain` (spec 038).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_sender_domain: Option<String>,
    pub mailclass: String,
    pub egress_pool: String,
    pub enabled: bool,
}

/// Longest name of a routing rule, in characters.
pub const MAX_RULE_NAME: usize = 100;

impl RoutingRule {
    /// Its name or, if it has none, what it matches and where it sends.
    #[must_use]
    pub fn label(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let filled = |v: &Option<String>| v.clone().filter(|v| !v.is_empty());
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let first = &self.match_conditions["any"][0];
        let from = filled(&self.match_sender_domain).filter(|_| self.match_type == "sender_domain");
        let what = from
            .map(|domain| format!("from {domain}"))
            .or_else(|| filled(&self.match_recipient))
            .filter(|_| !matches!(self.match_type.as_str(), "sender_ip" | "mailclass"))
            .or_else(|| filled(&self.match_sender_ip).filter(|_| self.match_type != "mailclass"))
            .unwrap_or_else(|| match filled(&self.match_header) {
                _ if first.is_object() => {
                    format!("{}: {}", text(&first["header"]), text(&first["value"]))
                }
                Some(header) => format!("{header}: {}", text(&self.match_conditions["equals"])),
                None => format!("priority {}", self.priority),
            });
        let label = format!("{what} to {}", self.egress_pool);
        label.chars().take(MAX_RULE_NAME).collect()
    }
}

/// A delivery blueprint (seed + status).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeliveryBlueprint {
    pub id: Uuid,
    pub name: String,
    pub content: Value,
    pub status: String,
}

/// A shaping/TSA automation rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AutomationRule {
    pub id: Uuid,
    pub name: String,
    pub rule: Value,
    pub status: String,
}

// ---- US3: observation (mail records + worker errors) ----

/// A KumoMTA structured log record persisted to the `mail_records` hypertable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MailRecord {
    pub id: Uuid,
    /// KumoMTA's record id — the idempotency/dedupe key.
    pub kumo_id: String,
    pub kind: String,
    pub recipient: Option<String>,
    pub sender: Option<String>,
    pub from_header: Option<String>,
    pub domain: Option<String>,
    pub mailclass: Option<String>,
    pub classification: Option<String>,
    pub egress_source: Option<String>,
    /// The routing rule at that time. Empty: none matched. `None`: not known.
    pub routing_rule: Option<String>,
    pub diagnostic: Option<String>,
    pub response: Option<String>,
    pub next_attempt: Option<chrono::DateTime<chrono::Utc>>,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// Message size in bytes as reported by KumoMTA, or `None`.
    pub size_bytes: Option<i64>,
    /// Name of the cause of a failure (spec 037). `None`: no failure, or not judged.
    pub cause: Option<String>,
}

/// A recorded worker failure (`worker_error_logs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkerError {
    pub id: Uuid,
    pub worker: String,
    pub error: String,
    pub context: Value,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
}

// ---- US4: deliverability ----

/// A DKIM signing domain. The private key is encrypted at rest and never
/// surfaced in API DTOs; the public key powers the published DNS TXT record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DkimDomain {
    pub id: Uuid,
    pub domain: String,
    pub selector: String,
    pub public_key: String,
    pub enabled: bool,
}

/// A suppression-list entry (durable mirror of the Redis set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuppressionEntry {
    pub id: Uuid,
    pub address: String,
    pub mailclass: String,
    pub reason: String,
    pub source: String,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Per-domain outbound TLS policy for broken-cert receivers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TlsPolicy {
    pub id: Uuid,
    pub domain: String,
    pub mode: String, // require | relax | disable
}

/// A captured async DSN (delivery status notification).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DsnMessage {
    pub id: Uuid,
    pub verp: Option<String>,
    pub recipient: Option<String>,
    pub classification: Option<String>,
    pub diagnostic: Option<String>,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
}

/// A feedback loop (FBL) registration for a domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeedbackLoop {
    pub id: Uuid,
    pub domain: String,
    pub endpoint: String,
    pub require_verification: bool,
    pub verified: bool,
}

/// A parsed ARF feedback report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeedbackReport {
    pub id: Uuid,
    pub feedback_type: Option<String>,
    pub original_rcpt: Option<String>,
    pub user_agent: Option<String>,
    pub verified: bool,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
}

/// A parsed DMARC aggregate report header + rollup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DmarcReport {
    pub id: Uuid,
    pub org_name: Option<String>,
    pub report_id: Option<String>,
    pub domain: Option<String>,
    /// The period the report covers.
    pub date_begin: Option<chrono::DateTime<chrono::Utc>>,
    pub date_end: Option<chrono::DateTime<chrono::Utc>>,
    /// The policy the domain published then: `none`, `quarantine` or `reject`.
    pub policy_p: Option<String>,
    /// The share of mail the policy applies to, in percent.
    pub policy_pct: Option<i32>,
    pub received_at: chrono::DateTime<chrono::Utc>,
    pub records: Vec<DmarcRecord>,
}

/// A per-source-IP DMARC row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DmarcRecord {
    pub source_ip: Option<String>,
    pub count: i32,
    pub disposition: Option<String>,
    pub dkim_result: Option<String>,
    pub spf_result: Option<String>,
}

// ---- US5: inbound routing + rspamd ----

/// An inbound route: how mail for a domain is delivered + whether it is scanned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InboundRoute {
    pub id: Uuid,
    pub domain: String,
    pub kind: String,        // maildir | forward | webhook
    pub destination: String, // path | smarthost | webhook url
    pub spam_scan: String,   // off | tag | enforce
    pub match_kind: String,  // address | domain (address wins, FR-033)
    pub webhook_sign: bool,  // US4: sign webhook POSTs (secret from kumod env)
    /// AES-GCM token of the webhook signing secret (FR-032). Never serialized
    /// (skipped), never returned by the API, never rendered into the policy — it
    /// is decrypted only to materialize the node-local env file for kumod.
    #[serde(skip)]
    pub webhook_secret_enc: String,
    pub enabled: bool,
}

/// A recorded rspamd scan verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RspamdResult {
    pub id: Uuid,
    pub message_id: String,
    pub score: f64,
    pub action: String,
    pub symbols: Value,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
}

// ---- US6: inbox/ESP monitoring ----

/// A monitored mailbox account (credentials are encrypted + never serialized).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonitoringAccount {
    pub id: Uuid,
    pub provider: String,
    pub protocol: String, // imap | pop3
    pub host: String,
    pub port: i32,
    pub username: String,
    pub enabled: bool,
}

/// A per-probe lifecycle event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProbeEvent {
    pub id: Uuid,
    pub probe_id: Uuid,
    pub event: String,
    pub detail: Value,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
}

// ---- US7: operations ----

/// Singleton global settings that override process-config defaults (FR-036).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GlobalSettings {
    /// A domain, or a pattern with `{domain}` (spec 026).
    pub bounce_domain: String,
    /// Mail gets a signed return address at the bounce domain, on every node (spec 026).
    pub signed_return_addresses: bool,
    pub suppression_ttl_secs: i64,
    pub auto_suppress_hard_bounces: bool,
    pub soft_bounce_threshold: i32,
    pub fbl_require_verification: bool,
    /// Record receptions and failed attempts too (spec 012).
    pub record_message_events: bool,
    /// Sending limits are counted over all nodes (spec 028).
    pub cluster_throttles: bool,
    /// Mail without a Message-ID gets one (spec 036).
    pub add_message_id: bool,
    /// The policy notes how each message was submitted, routed and signed (spec 041).
    pub record_message_facts: bool,
    /// Seconds for which a message is retried (spec 037). `None`: as long as KumoMTA
    /// does by itself.
    pub max_retry_secs: Option<u32>,
    /// DNS servers (`ip:port`) that the checks ask instead of the resolver of the node.
    /// Empty: the resolver of the node.
    pub check_dns_servers: Vec<String>,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            bounce_domain: String::new(),
            signed_return_addresses: false,
            suppression_ttl_secs: 2_592_000,
            auto_suppress_hard_bounces: true,
            soft_bounce_threshold: 5,
            fbl_require_verification: true,
            record_message_events: false,
            cluster_throttles: false,
            add_message_id: false,
            record_message_facts: false,
            max_retry_secs: None,
            check_dns_servers: Vec::new(),
        }
    }
}

/// A subject-line classification rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubjectClassification {
    pub id: Uuid,
    pub name: String,
    pub pattern: String,
    pub label: String,
    pub use_llm: bool,
    pub enabled: bool,
}

/// An event-processing sink (redis | webhook | greenarrow).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EventProcessor {
    pub id: Uuid,
    pub name: String,
    pub driver: String,
    pub endpoint: String,
    pub enabled: bool,
}

/// A per-table TimescaleDB retention policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RetentionPolicy {
    pub id: Uuid,
    pub table_name: String,
    pub compress_after_days: i32,
    pub drop_after_days: i32,
}

/// System-monitor settings (singleton).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonitorSettings {
    pub enabled: bool,
    pub notify_email: String,
    pub thresholds: Value,
}

// ---- US8: injection API ----

/// A managed injection credential (password never serialized).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InjectionCredential {
    pub id: Uuid,
    pub name: String,
    pub username: String,
    pub enabled: bool,
    pub max_recipients: i32,
}
