//! Repository traits. Business logic depends on these abstractions; concrete
//! sqlx/redis implementations live in `iris-db` / `iris-redis` (Principle VI).
//!
//! One trait per aggregate is added as its user story lands; this module starts
//! with the identity/audit aggregates needed by US1 and a generic CRUD shape the
//! later aggregates follow.

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::dmarc_stats::{DmarcFilter, DmarcStats};
use crate::entity::{AutomationRule, DeliveryBlueprint, Listener, RoutingRule, Vmta, VmtaGroup};
use crate::error::DomainResult;
use crate::model::{Page, Pagination, Search};

/// A persisted user, safe to surface in API DTOs (no secrets).
#[derive(Debug, Clone)]
pub struct UserRecord {
    pub id: Uuid,
    pub email: String,
    pub enabled: bool,
    pub mfa_enrolled: bool,
    pub mfa_confirmed: bool,
    pub roles: Vec<String>,
}

/// Internal credential view used only by the auth use cases — carries the
/// password hash and the *encrypted* MFA secret. Never serialized to the API.
#[derive(Clone)]
pub struct UserCredentials {
    pub id: Uuid,
    pub email: String,
    pub enabled: bool,
    pub password_hash: String,
    /// Encrypted MFA secret token (as produced by `iris-secrets`), or `None`.
    pub mfa_secret_enc: Option<String>,
    pub mfa_confirmed: bool,
    pub roles: Vec<String>,
}

impl std::fmt::Debug for UserCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the hash or the (encrypted) secret.
        f.debug_struct("UserCredentials")
            .field("id", &self.id)
            .field("email", &self.email)
            .field("enabled", &self.enabled)
            .field("mfa_confirmed", &self.mfa_confirmed)
            .field("roles", &self.roles)
            .finish_non_exhaustive()
    }
}

/// Input to create a user.
#[derive(Debug, Clone)]
pub struct NewUser {
    pub email: String,
    pub password_hash: String,
    pub enabled: bool,
    pub roles: Vec<String>,
}

/// A partial update to a user. `None` fields are left unchanged (immutable
/// update: the repository returns a fresh record).
#[derive(Debug, Clone, Default)]
pub struct UserUpdate {
    pub enabled: Option<bool>,
    pub roles: Option<Vec<String>>,
}

/// Identity persistence (US1).
#[async_trait]
pub trait UserRepository: Send + Sync {
    async fn count(&self) -> DomainResult<u64>;
    async fn find_by_email(&self, email: &str) -> DomainResult<Option<UserRecord>>;
    async fn get(&self, id: Uuid) -> DomainResult<Option<UserRecord>>;
    async fn list(&self, page: Pagination) -> DomainResult<Page<UserRecord>> {
        self.search(Search::new(page, None)).await
    }
    async fn search(&self, search: Search) -> DomainResult<Page<UserRecord>>;

    /// Credential view for authentication (includes secrets).
    async fn credentials_by_email(&self, email: &str) -> DomainResult<Option<UserCredentials>>;
    async fn credentials_by_id(&self, id: Uuid) -> DomainResult<Option<UserCredentials>>;

    /// Create a user; `Conflict` if the email already exists.
    async fn create(&self, new: NewUser) -> DomainResult<UserRecord>;
    /// Apply a partial update; `NotFound` if the id is unknown.
    async fn update(&self, id: Uuid, change: UserUpdate) -> DomainResult<UserRecord>;
    async fn set_password_hash(&self, id: Uuid, hash: &str) -> DomainResult<()>;

    /// Store the encrypted MFA secret and mark enrolled (not yet confirmed).
    async fn set_mfa_secret(&self, id: Uuid, encrypted: &str) -> DomainResult<()>;
    /// Mark MFA confirmed (enrollment complete).
    async fn confirm_mfa(&self, id: Uuid) -> DomainResult<()>;
    /// Clear the MFA secret and the enrolled/confirmed flags.
    async fn clear_mfa(&self, id: Uuid) -> DomainResult<()>;

    /// Number of *enabled* users that hold `role` (for last-owner safety).
    async fn count_enabled_with_role(&self, role: &str) -> DomainResult<u64>;
}

/// A role with its granted permission wire-strings.
#[derive(Debug, Clone)]
pub struct RoleRecord {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub builtin: bool,
    pub permissions: Vec<String>,
}

/// Role/permission persistence (US1).
#[async_trait]
pub trait RoleRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<RoleRecord>>;
    /// Union of permission strings granted by the named roles (for session claims).
    async fn permissions_for_roles(&self, roles: &[String]) -> DomainResult<Vec<String>>;
}

/// An audit entry to record (actor/action/target/status) — spec FR-010.
#[derive(Debug, Clone)]
pub struct NewAuditEntry {
    pub actor_user_id: Option<Uuid>,
    pub actor_email: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub success: bool,
    pub detail: serde_json::Value,
    pub request_id: Option<String>,
}

/// A persisted audit entry (read view).
#[derive(Debug, Clone)]
pub struct AuditRecord {
    pub id: Uuid,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub actor_email: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub success: bool,
    pub detail: serde_json::Value,
}

/// Audit-log persistence (US1).
#[async_trait]
pub trait AuditRepository: Send + Sync {
    async fn record(&self, entry: NewAuditEntry) -> DomainResult<()>;
    async fn list(&self, page: Pagination) -> DomainResult<Page<AuditRecord>> {
        self.search(Search::new(page, None)).await
    }
    async fn search(&self, search: Search) -> DomainResult<Page<AuditRecord>>;
}

// ----------------------------------------------------------------------------
// Outbound configuration (US2)
// ----------------------------------------------------------------------------

/// Create/replace input for a listener (mutable fields only).
#[derive(Debug, Clone)]
pub struct NewListener {
    pub name: String,
    pub kind: String,
    pub bind: String,
    pub port: i32,
    pub hostname: String,
    pub relay_allowlist: Vec<String>,
    pub tls_enabled: bool,
    pub tls_cert_path: String,
    pub tls_key_path: String,
    pub require_auth: bool,
    pub max_message_size: i64,
    /// Spec 007: authorized header `From:` domains (submission listeners).
    pub allowed_from_domains: Vec<String>,
    /// Spec 008: per-node scope. `None` = all nodes; `Some(node_id)` = that node.
    pub node_id: Option<String>,
    pub enabled: bool,
}

/// Create/replace input for a VMTA.
#[derive(Debug, Clone)]
pub struct NewVmta {
    pub name: String,
    pub ip_address: String,
    pub ehlo_domain: String,
    pub tls_mode: String,
    pub egress_identity: Option<String>,
    /// Optional kumo-proxy SOCKS5 server (`host:port`) for cross-node egress.
    pub proxy_server: Option<String>,
    /// Spec 008: the cluster node that owns/binds this egress IP (`None` = unmanaged).
    pub owner_node: Option<String>,
    pub enabled: bool,
}

impl NewVmta {
    /// # Errors
    /// The address must be one IP address: KumoMTA refuses anything else.
    pub fn validate(&self) -> DomainResult<()> {
        crate::vmta_address::check(&self.ip_address)
    }
}

/// Create/replace input for a VMTA group (members by vmta id + weight).
#[derive(Debug, Clone)]
pub struct NewVmtaGroup {
    pub name: String,
    pub enabled: bool,
    pub members: Vec<(Uuid, i32)>,
}

/// Create/replace input for a routing rule.
#[derive(Debug, Clone)]
pub struct NewRoutingRule {
    /// `None` leaves it as it is.
    pub name: Option<String>,
    pub priority: i32,
    pub match_type: String,
    pub match_header: Option<String>,
    pub match_conditions: Value,
    pub match_recipient: Option<String>,
    pub match_sender_ip: Option<String>,
    pub match_sender_domain: Option<String>,
    pub mailclass: String,
    pub egress_pool: String,
    pub enabled: bool,
}

/// Create/replace input for a delivery blueprint.
#[derive(Debug, Clone)]
pub struct NewBlueprint {
    pub name: String,
    pub content: Value,
    pub status: String,
}

/// Create/replace input for an automation rule.
#[derive(Debug, Clone)]
pub struct NewAutomationRule {
    pub name: String,
    pub rule: Value,
    pub status: String,
}

/// Persistence for the outbound configuration aggregates (US2). Reads feed both
/// the CRUD API and the policy `ConfigSnapshot`.
#[async_trait]
pub trait OutboundRepository: Send + Sync {
    // Listeners
    async fn list_listeners(&self) -> DomainResult<Vec<Listener>>;
    async fn create_listener(&self, new: NewListener) -> DomainResult<Listener>;
    async fn update_listener(&self, id: Uuid, new: NewListener) -> DomainResult<Listener>;

    // VMTAs
    async fn list_vmtas(&self) -> DomainResult<Vec<Vmta>>;
    async fn create_vmta(&self, new: NewVmta) -> DomainResult<Vmta>;
    async fn update_vmta(&self, id: Uuid, new: NewVmta) -> DomainResult<Vmta>;

    // VMTA groups
    async fn list_vmta_groups(&self) -> DomainResult<Vec<VmtaGroup>>;
    async fn create_vmta_group(&self, new: NewVmtaGroup) -> DomainResult<VmtaGroup>;
    async fn update_vmta_group(&self, id: Uuid, new: NewVmtaGroup) -> DomainResult<VmtaGroup>;

    // Routing rules
    async fn list_routing_rules(&self) -> DomainResult<Vec<RoutingRule>>;
    async fn create_routing_rule(&self, new: NewRoutingRule) -> DomainResult<RoutingRule>;
    async fn update_routing_rule(&self, id: Uuid, new: NewRoutingRule)
        -> DomainResult<RoutingRule>;

    /// `None`: such mail leaves from the address of the machine.
    async fn default_route(&self) -> DomainResult<Option<DefaultRoute>>;
    async fn set_default_route(&self, route: Option<&DefaultRoute>) -> DomainResult<()>;

    // Delivery blueprints
    async fn list_blueprints(&self) -> DomainResult<Vec<DeliveryBlueprint>>;
    async fn create_blueprint(&self, new: NewBlueprint) -> DomainResult<DeliveryBlueprint>;
    async fn update_blueprint(
        &self,
        id: Uuid,
        new: NewBlueprint,
    ) -> DomainResult<DeliveryBlueprint>;

    // Automation rules
    async fn list_automation(&self) -> DomainResult<Vec<AutomationRule>>;
    async fn create_automation(&self, new: NewAutomationRule) -> DomainResult<AutomationRule>;
    async fn update_automation(
        &self,
        id: Uuid,
        new: NewAutomationRule,
    ) -> DomainResult<AutomationRule>;
}

/// The VMTA or group for mail that no routing rule matches (spec 027).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultRoute {
    pub id: Uuid,
    pub name: String,
    pub is_group: bool,
}

/// Reads the active configuration (`config_state`), which cluster nodes adopt. It is
/// written by [`crate::ConfigHistoryRepository`].
#[async_trait]
pub trait ConfigStateRepository: Send + Sync {
    /// Current applied content + checksums + shared snapshot, or defaults if
    /// never applied.
    async fn get(&self) -> DomainResult<AppliedConfig>;
}

/// The last applied policy snapshot (from `config_state`).
#[derive(Debug, Clone, Default)]
pub struct AppliedConfig {
    pub content: String,
    pub checksum: String,
    pub init_checksum: String,
    /// Serialized shared `ConfigSnapshot` (spec 003). Empty before first publish.
    pub snapshot: String,
    /// Config epoch (== leader term at publish). Monotonic non-decreasing.
    pub epoch: i64,
    /// Minimum renderer format required to render `snapshot` (FR-026).
    pub policy_format: i32,
    pub applied_at: Option<chrono::DateTime<chrono::Utc>>,
    pub applied_by: Option<String>,
    /// Set if the nodes take it one after the other (spec 017).
    pub deployment: Option<i64>,
}

/// Persistence for the cluster node registry (`cluster_nodes`, spec 003 plane ②).
/// Facts are written via leader-validated [`NodeRegistryRepository::upsert_identity`];
/// convergence state via [`NodeRegistryRepository::set_adopted`]/`set_status`.
#[async_trait]
pub trait NodeRegistryRepository: Send + Sync {
    /// Upsert a node's self-declared identity facts (leader-validated). Does NOT
    /// touch operator intent and does NOT change `adopted_*` (FR-012/016).
    async fn upsert_identity(&self, reg: &crate::entity::NodeRegistration) -> DomainResult<()>;
    /// All registered nodes (shared state; drives the egress owner map + status).
    async fn list(&self) -> DomainResult<Vec<crate::entity::ClusterNode>>;
    /// One node by id, if present.
    async fn get(&self, node_id: &str) -> DomainResult<Option<crate::entity::ClusterNode>>;
    /// Record what a node uses now, with its status, and whether it refuses mail.
    async fn set_adopted(
        &self,
        node_id: &str,
        config: &AppliedConfig,
        status: &str,
        refuses_mail: bool,
    ) -> DomainResult<()>;
    /// What the node uses: snapshot, epoch, checksum and policy format. `None` if it was
    /// not recorded yet.
    async fn adopted(&self, node_id: &str) -> DomainResult<Option<AppliedConfig>>;
    /// Nodes and their adoption evidence in one observation. Backends may batch the read.
    async fn list_with_adopted(
        &self,
    ) -> DomainResult<Vec<(crate::entity::ClusterNode, Option<serde_json::Value>)>> {
        let mut observed = Vec::new();
        for node in self.list().await? {
            let snapshot = self
                .adopted(&node.node_id)
                .await?
                .and_then(|config| serde_json::from_str(&config.snapshot).ok());
            observed.push((node, snapshot));
        }
        Ok(observed)
    }
    /// Update only a node's status (e.g. `conflict`, `down`).
    async fn set_status(&self, node_id: &str, status: &str) -> DomainResult<()>;
    /// Operator write (spec 008): set a node's kumo-proxy endpoint — the SOCKS5
    /// `host:port` peers use to egress through IPs this node owns. The only
    /// per-node egress fact now (listeners live in the shared catalog scoped by
    /// `Listener.node_id`; egress IP ownership lives on `Vmta.owner_node`).
    async fn set_proxy_endpoint(
        &self,
        node_id: &str,
        proxy_endpoint: Option<&str>,
    ) -> DomainResult<()>;
    /// The node id currently owning `ip` (if any), for egress-IP conflict
    /// detection and the egress owner map (FR-014/015). Excludes `exclude` (the
    /// node re-registering its own IPs).
    async fn owner_of_ip(&self, ip: &str, exclude: &str) -> DomainResult<Option<String>>;
}

// ---- US3: observation repositories ----

use crate::entity::{MailRecord, WorkerError};

/// Input for persisting a parsed KumoMTA log record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewMailRecord {
    pub kumo_id: String,
    pub kind: String,
    pub recipient: Option<String>,
    pub sender: Option<String>,
    pub from_header: Option<String>,
    pub domain: Option<String>,
    pub mailclass: Option<String>,
    pub classification: Option<String>,
    pub egress_source: Option<String>,
    pub diagnostic: Option<String>,
    pub response: Option<String>,
    pub next_attempt: Option<chrono::DateTime<chrono::Utc>>,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// Message size in bytes, as reported by KumoMTA (`size`). `None` when the
    /// record carries no size.
    pub size_bytes: Option<i64>,
    /// Attempts before this one.
    pub attempt: Option<i32>,
    /// Name of the other server.
    pub peer: Option<String>,
    pub queue: Option<String>,
    /// KumoMTA's id of the node.
    pub node: Option<String>,
    /// Key of the [`crate::Provider`] it was sent to.
    pub provider: Option<String>,
    /// The routing rule that matched. Empty: none did. `None`: not known.
    pub routing_rule: Option<String>,
    /// Name of the [`crate::cause::Cause`] of a failure. `None`: no failure, or not judged.
    pub cause: Option<String>,
    /// How the message was submitted, routed and signed (spec 041).
    pub facts: crate::message_facts::MessageFacts,
}

/// Filters for the Mail Logs query.
#[derive(Debug, Clone, Default)]
pub struct MailRecordFilter {
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    pub source: Option<String>,
    pub kind: Option<String>,
    pub domain: Option<String>,
    pub recipient: Option<String>,
    pub classification: Option<String>,
    /// Name of a routing rule. Empty: mail that no rule matched.
    pub routing_rule: Option<String>,
    /// Name of a cause of failures (spec 037).
    pub cause: Option<String>,
}

/// Persistence for mail records (the ingested KumoMTA logs).
#[async_trait]
pub trait MailRecordRepository: Send + Sync {
    /// A bounded, newest-first sample of recorded final bounce replies.
    async fn bounce_sample(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<Vec<String>>;

    /// Insert idempotently on `kumo_id`; returns `true` if a new row was created,
    /// `false` if the record already existed (dedupe on redelivery).
    async fn insert(&self, rec: NewMailRecord) -> DomainResult<bool>;
    async fn list(
        &self,
        filter: MailRecordFilter,
        page: Pagination,
    ) -> DomainResult<Page<MailRecord>> {
        self.search(filter, Search::new(page, None)).await
    }
    async fn search(
        &self,
        filter: MailRecordFilter,
        search: Search,
    ) -> DomainResult<Page<MailRecord>>;
    async fn get(&self, id: Uuid) -> DomainResult<MailRecord>;
    /// The next scheduled delivery attempt for a record, if any.
    async fn next_attempt(&self, id: Uuid) -> DomainResult<Option<chrono::DateTime<chrono::Utc>>>;
}

/// Persistence for worker error logs.
#[async_trait]
pub trait WorkerErrorRepository: Send + Sync {
    async fn record(&self, worker: &str, error: &str, context: Value) -> DomainResult<()>;
    async fn list(&self, page: Pagination) -> DomainResult<Page<WorkerError>> {
        self.search(Search::new(page, None)).await
    }
    async fn search(&self, search: Search) -> DomainResult<Page<WorkerError>>;
}

// ---- US4: deliverability repositories ----

use crate::entity::{
    DkimDomain, DmarcReport, DsnMessage, FeedbackLoop, FeedbackReport, SuppressionEntry, TlsPolicy,
};

/// A new DKIM domain with its (already encrypted) private key + public key.
#[derive(Debug, Clone)]
pub struct NewDkimDomain {
    pub domain: String,
    pub selector: String,
    pub private_key_enc: String,
    pub public_key: String,
}

/// A suppression request (manual or automatic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSuppression {
    pub address: String,
    pub mailclass: String,
    pub reason: String,
    pub source: String,
    pub ttl_secs: Option<u64>,
}

/// The `source` of a suppression an operator made by hand. Every other source is
/// automatic and never overrides an active manual entry (spec 009 FR-005).
pub const SUPPRESSION_SOURCE_MANUAL: &str = "manual";

/// A received delivery-status notification, ready to store.
#[derive(Debug, Clone, Default)]
pub struct NewDsn {
    /// The stream entry it came from; a repeated id is stored once.
    pub stream_id: Option<String>,
    pub verp: Option<String>,
    pub recipient: Option<String>,
    pub classification: String,
    pub raw: String,
    /// The message it is about, if its signed return address proves that.
    pub message_id: Option<String>,
}

/// A complaint to store.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewFeedbackReport {
    pub feedback_type: Option<String>,
    pub original_rcpt: Option<String>,
    pub user_agent: Option<String>,
    pub verified: bool,
    pub raw: String,
    /// The message it is about, if its signed return address proves that.
    pub message_id: Option<String>,
}

/// What an event means for its recipient, if it is new.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum IngestEffect {
    #[default]
    None,
    /// Suppress at once.
    Suppress(NewSuppression),
    /// Count a soft bounce and suppress when `threshold` is reached.
    SoftBounce {
        threshold: u32,
        suppression: NewSuppression,
    },
    /// Count a failure that matched a bounce rule and suppress when `threshold` is
    /// reached.
    RuleBounce {
        rule_id: Uuid,
        threshold: u32,
        suppression: NewSuppression,
    },
    /// Forget the failures of this address.
    Delivered { address: String },
    /// Count a failure towards the threshold of its cause (spec 037). `legacy`: what
    /// else happens, as before; nothing if the policy of the cause is on.
    Cause {
        count: crate::cause_policy::CauseCount,
        legacy: Box<IngestEffect>,
    },
}

/// What ingesting one event changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IngestOutcome {
    /// False when the event had been stored before; then nothing changed.
    pub inserted: bool,
    /// The event put a suppression in force.
    pub suppressed: bool,
}

/// Stores an event together with its consequences, all or nothing (spec 009
/// FR-001), and exactly once however often it is delivered (FR-006).
#[async_trait]
pub trait IngestRepository: Send + Sync {
    async fn ingest_mail(
        &self,
        record: NewMailRecord,
        effect: IngestEffect,
    ) -> DomainResult<IngestOutcome>;
    /// Store something that is not the result of its message, once per `key` (spec
    /// 012). True if it is new.
    async fn ingest_event(&self, record: NewMailRecord, key: &str) -> DomainResult<bool>;
    /// Store a failed attempt like [`Self::ingest_event`], together with what it means
    /// for its recipient (spec 037), all or nothing and once per `key`.
    async fn ingest_attempt(
        &self,
        record: NewMailRecord,
        key: &str,
        effect: IngestEffect,
    ) -> DomainResult<IngestOutcome>;
    async fn ingest_dsn(&self, dsn: NewDsn, effect: IngestEffect) -> DomainResult<IngestOutcome>;
    /// Whom the message was sent to, if Mail Logs (still) know it.
    async fn message_recipient(&self, message_id: &str) -> DomainResult<Option<String>>;
}

/// Keeps the fast suppression lookup equal to the durable list (spec 009 D2).
#[async_trait]
pub trait SuppressionProjection: Send + Sync {
    /// Import, reseed and apply whatever is outstanding. Returns the number of
    /// addresses brought up to date.
    async fn sync_pending(&self) -> DomainResult<u64>;
}

/// DKIM domain persistence + signing-key retrieval.
#[async_trait]
pub trait DkimRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<DkimDomain>>;
    async fn create(&self, new: NewDkimDomain) -> DomainResult<DkimDomain>;
    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<DkimDomain>;
    /// All enabled domains with their *encrypted* private keys (for the renderer).
    async fn signing_material(&self) -> DomainResult<Vec<(String, String, String)>>;
}

/// Suppression persistence spanning the Redis cache and the DB mirror.
#[async_trait]
pub trait SuppressionRepository: Send + Sync {
    async fn upsert(&self, new: NewSuppression) -> DomainResult<SuppressionEntry>;
    async fn list(&self, page: Pagination) -> DomainResult<Page<SuppressionEntry>>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
    /// SMTP-time check: is `address` currently suppressed (cache-first)?
    async fn is_suppressed(&self, address: &str) -> DomainResult<bool>;
}

/// TLS-policy persistence.
#[async_trait]
pub trait TlsPolicyRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<TlsPolicy>>;
    async fn upsert(&self, domain: &str, mode: &str) -> DomainResult<TlsPolicy>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
}

/// The bounce messages that were received.
#[async_trait]
pub trait DsnRepository: Send + Sync {
    async fn list_dsn(&self, page: Pagination) -> DomainResult<Page<DsnMessage>> {
        self.search_dsn(Search::new(page, None)).await
    }
    async fn search_dsn(&self, search: Search) -> DomainResult<Page<DsnMessage>>;
}

/// Feedback-loop + ARF report persistence.
#[async_trait]
pub trait FeedbackRepository: Send + Sync {
    async fn list_loops(&self) -> DomainResult<Vec<FeedbackLoop>>;
    async fn upsert_loop(
        &self,
        domain: &str,
        endpoint: &str,
        require_verification: bool,
    ) -> DomainResult<FeedbackLoop>;
    async fn verify_loop(&self, id: Uuid) -> DomainResult<FeedbackLoop>;
    async fn list_reports(&self, page: Pagination) -> DomainResult<Page<FeedbackReport>> {
        self.search_reports(Search::new(page, None)).await
    }
    async fn search_reports(&self, search: Search) -> DomainResult<Page<FeedbackReport>>;
    async fn record_report(&self, report: NewFeedbackReport) -> DomainResult<()>;
}

/// DMARC aggregate-report persistence.
#[async_trait]
pub trait DmarcRepository: Send + Sync {
    async fn upsert_report(&self, report: &DmarcReport) -> DomainResult<()>;
    async fn list_reports(&self, page: Pagination) -> DomainResult<Page<DmarcReport>> {
        self.search_reports(Search::new(page, None)).await
    }
    async fn search_reports(&self, search: Search) -> DomainResult<Page<DmarcReport>> {
        self.search_reports_in_domain(search, None).await
    }
    async fn search_reports_in_domain(
        &self,
        search: Search,
        domain: Option<&str>,
    ) -> DomainResult<Page<DmarcReport>>;
    async fn domains(&self) -> DomainResult<Vec<(String, i64)>>;
    /// The reports of the filter, counted together.
    async fn stats(&self, _filter: &DmarcFilter) -> DomainResult<DmarcStats> {
        Ok(DmarcStats::default())
    }
}

// ---- US5: inbound repositories ----

use crate::entity::{InboundRoute, RspamdResult};

/// A new/updated inbound route.
#[derive(Debug, Clone)]
pub struct NewInboundRoute {
    pub domain: String,
    pub kind: String,
    pub destination: String,
    pub spam_scan: String,
    /// `address` | `domain` (US4, FR-033); empty defaults to `domain`.
    pub match_kind: String,
    /// US4: sign webhook POSTs with an HMAC (secret materialized to kumod env).
    pub webhook_sign: bool,
    /// AES-GCM token of the webhook signing secret (FR-032), already encrypted by
    /// the caller. Empty when unsigned. Required (non-empty) when a webhook route
    /// sets `webhook_sign`. Never logged or rendered.
    pub webhook_secret_enc: String,
    pub enabled: bool,
}

impl NewInboundRoute {
    /// Validate an inbound route's delivery fields at the boundary (spec 004 US4,
    /// data-model **InboundRouteDelivery**): the action is one of the known kinds,
    /// exactly that action's required destination shape is present (an absolute
    /// `maildir_path`, or a parseable http(s) `webhook_url`), and the scan/match
    /// enums are valid. A signed webhook route MUST carry an (already-encrypted)
    /// signing secret; the plaintext is handled out-of-band and never seen here.
    ///
    /// # Errors
    /// Returns a validation error describing the first field that is invalid.
    pub fn validate(&self) -> crate::DomainResult<()> {
        use crate::DomainError;
        if !matches!(
            self.kind.as_str(),
            "maildir" | "forward" | "webhook" | crate::lmtp::KIND
        ) {
            return Err(DomainError::validation(
                "type must be maildir|forward|webhook|lmtp",
            ));
        }
        if !matches!(self.spam_scan.as_str(), "off" | "tag" | "enforce") {
            return Err(DomainError::validation("spam_scan must be off|tag|enforce"));
        }
        if !matches!(self.match_kind.as_str(), "" | "address" | "domain") {
            return Err(DomainError::validation("match_kind must be address|domain"));
        }
        match self.kind.as_str() {
            crate::lmtp::KIND => {
                crate::lmtp::LmtpTarget::parse(&self.destination)?;
                if self.webhook_sign {
                    return Err(DomainError::validation(
                        "webhook_sign is only for webhook routes",
                    ));
                }
            }
            "maildir" => {
                if !self.destination.starts_with('/') {
                    return Err(DomainError::validation(
                        "maildir destination must be an absolute path",
                    ));
                }
            }
            "webhook" => {
                let ok = self.destination.starts_with("http://")
                    || self.destination.starts_with("https://");
                if !ok {
                    return Err(DomainError::validation(
                        "webhook destination must be an http(s) URL",
                    ));
                }
                if self.webhook_sign && self.webhook_secret_enc.is_empty() {
                    return Err(DomainError::validation(
                        "a signed webhook route requires a signing secret",
                    ));
                }
            }
            _ => {
                if self.destination.trim().is_empty() {
                    return Err(DomainError::validation(
                        "a forward route needs a destination, for example relay.internal:25",
                    ));
                }
            }
        }
        // Only webhook routes may carry a signing secret.
        if self.kind != "webhook" && !self.webhook_secret_enc.is_empty() {
            return Err(DomainError::validation(
                "only webhook routes may set a signing secret",
            ));
        }
        Ok(())
    }
}

/// Inbound-route persistence + dispatch lookup.
#[async_trait]
pub trait InboundRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<InboundRoute>>;
    async fn create(&self, new: NewInboundRoute) -> DomainResult<InboundRoute>;
    async fn update(&self, id: Uuid, new: NewInboundRoute) -> DomainResult<InboundRoute>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
    /// Select the route serving `domain`, if any (dispatch decision).
    async fn route_for(&self, domain: &str) -> DomainResult<Option<InboundRoute>>;
    /// `(domain, encrypted_secret)` for every enabled signed webhook route, used by
    /// the per-node secret materializer to write the `0600` env file kumod reads
    /// (FR-032). The plaintext never leaves the materializer. Default returns none
    /// so stub/non-DB repos need not implement it.
    async fn webhook_signing_material(&self) -> DomainResult<Vec<(String, String)>> {
        Ok(Vec::new())
    }
}

/// rspamd filter-result persistence.
#[async_trait]
pub trait RspamdRepository: Send + Sync {
    async fn record(
        &self,
        message_id: &str,
        score: f64,
        action: &str,
        symbols: Value,
    ) -> DomainResult<()>;
    async fn list(&self, page: Pagination) -> DomainResult<Page<RspamdResult>> {
        self.search(Search::new(page, None)).await
    }
    async fn search(&self, search: Search) -> DomainResult<Page<RspamdResult>>;
}

// ---- US6: monitoring repositories ----

/// A new monitored mailbox account (password already encrypted).
#[derive(Debug, Clone)]
pub struct NewMonitoringAccount {
    pub provider: String,
    pub protocol: String,
    pub host: String,
    pub port: i32,
    pub username: String,
    pub password_enc: String,
    pub enabled: bool,
}

// ---- US7: operations repositories ----

use crate::entity::{EventProcessor, GlobalSettings, MonitorSettings, SubjectClassification};

/// Global-settings read/write (singleton).
#[async_trait]
pub trait GlobalSettingsRepository: Send + Sync {
    async fn get(&self) -> DomainResult<GlobalSettings>;
    async fn update(&self, settings: GlobalSettings) -> DomainResult<GlobalSettings>;
}

/// Subject-classification CRUD.
#[async_trait]
pub trait ClassificationRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<SubjectClassification>>;
    async fn create(
        &self,
        name: &str,
        pattern: &str,
        label: &str,
        use_llm: bool,
    ) -> DomainResult<SubjectClassification>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
}

/// Event-processor CRUD.
#[async_trait]
pub trait EventProcessorRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<EventProcessor>>;
    async fn create(
        &self,
        name: &str,
        driver: &str,
        endpoint: &str,
    ) -> DomainResult<EventProcessor>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
}

/// System-monitor settings (singleton).
#[async_trait]
pub trait MonitorRepository: Send + Sync {
    async fn get(&self) -> DomainResult<MonitorSettings>;
    async fn update(&self, settings: MonitorSettings) -> DomainResult<MonitorSettings>;
}

/// Dashboard summary read model (counts over persisted logs).
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DashboardSummary {
    /// Set while older mail is still being counted; everything since then is.
    pub counted_from: Option<chrono::DateTime<chrono::Utc>>,
    pub total_messages: i64,
    pub bounces: i64,
    pub suppressions: i64,
    pub probes: i64,
}

/// A `{ label, count }` row from a GROUP BY aggregation.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LabeledCount {
    pub label: String,
    pub count: i64,
}

/// Delivered vs failed counts for one dimension value (domain or VMTA).
#[derive(Debug, Clone, serde::Serialize)]
pub struct OutcomeBreakdown {
    pub label: String,
    pub delivered: i64,
    pub bounced: i64,
    pub deferred: i64,
    pub total: i64,
}

/// A time bucket of mail volume split by outcome.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VolumeBucket {
    pub bucket: chrono::DateTime<chrono::Utc>,
    pub delivered: i64,
    pub bounced: i64,
    pub other: i64,
}

/// A message-size histogram bin (`max_bytes = None` is the open-ended top bin).
#[derive(Debug, Clone, serde::Serialize)]
pub struct SizeBin {
    pub label: String,
    pub max_bytes: Option<i64>,
    pub count: i64,
}

/// Rich dashboard statistics for the charts section.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DashboardStats {
    /// Count per record type (Delivery, Bounce, …) — the delivery-rate breakdown.
    pub by_type: Vec<LabeledCount>,
    /// Top destination domains by volume, with per-outcome split.
    pub top_domains: Vec<OutcomeBreakdown>,
    /// Per-VMTA (egress source) volume, with per-outcome split.
    pub by_vmta: Vec<OutcomeBreakdown>,
    /// Failure / classification reasons (includes rspamd `spam_block`).
    pub by_classification: Vec<LabeledCount>,
    /// Volume over time, split by outcome.
    pub volume: Vec<VolumeBucket>,
    /// Message-size histogram.
    pub size_histogram: Vec<SizeBin>,
    /// Average message size in bytes over records that report one (0 when none).
    pub avg_size_bytes: i64,
}

/// Dashboard aggregate reads.
#[async_trait]
pub trait DashboardRepository: Send + Sync {
    async fn summary(&self) -> DomainResult<DashboardSummary>;
    /// Rich aggregate statistics for the dashboard charts.
    async fn stats(&self) -> DomainResult<DashboardStats>;
}

// ---- US8: injection repository ----

use crate::entity::InjectionCredential;

/// A new injection credential (password already encrypted).
#[derive(Debug, Clone)]
pub struct NewInjectionCredential {
    pub name: String,
    pub username: String,
    pub password_enc: String,
    pub max_recipients: i32,
}

/// The encrypted credential material used to authenticate an injection request.
#[derive(Debug, Clone)]
pub struct InjectionAuthMaterial {
    pub credential: InjectionCredential,
    pub password_enc: String,
}

/// Injection-credential persistence + authentication lookup.
#[async_trait]
pub trait InjectionRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<InjectionCredential>>;
    async fn create(&self, new: NewInjectionCredential) -> DomainResult<InjectionCredential>;
    async fn set_password(&self, id: Uuid, password_enc: &str) -> DomainResult<()>;
    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<InjectionCredential>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
    /// Look up the encrypted material for a username (for authentication).
    async fn auth_material(&self, username: &str) -> DomainResult<Option<InjectionAuthMaterial>>;
}

/// Cached injection auth material (Valkey-backed; spec 002-cluster-ha US1 / D6):
/// everything the `/inject` hot path needs to authenticate a credential WITHOUT
/// a Postgres read. The password stays AES-GCM-encrypted (`password_enc`),
/// exactly as it is at rest — no plaintext secret is cached.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CachedInjectionAuth {
    pub id: Uuid,
    pub name: String,
    pub username: String,
    pub enabled: bool,
    pub max_recipients: i32,
    pub password_enc: String,
}

/// Write-through cache of injection auth material so authentication survives a
/// Postgres outage (spec 002-cluster-ha US1). Keyed by username, with an
/// id→username index so id-only mutations can refresh or invalidate it.
#[async_trait]
pub trait InjectionAuthCache: Send + Sync {
    async fn get_by_username(&self, username: &str) -> DomainResult<Option<CachedInjectionAuth>>;
    async fn username_for_id(&self, id: Uuid) -> DomainResult<Option<String>>;
    async fn put(&self, entry: &CachedInjectionAuth) -> DomainResult<()>;
    async fn invalidate_by_id(&self, id: Uuid) -> DomainResult<()>;
}
