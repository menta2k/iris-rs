//! Shared application state handed to handlers and extractors.

use std::sync::Arc;

use iris_auth::AuthService;
use iris_core::{
    AuditRepository, BounceRuleRepository, CertificateRepository, ClassificationRepository,
    DashboardRepository, DkimRepository, DmarcRepository, DomainError, EventProcessorRepository,
    FeedbackRepository, GlobalSettingsRepository, InboundRepository, IngestRepository,
    InjectionRepository, IntegrationSettings, MailRecordRepository, MessageRepository,
    MonitorRepository, MonitoringRepository, NotificationRepository, Notifier, OutboundRepository,
    RetentionRepository, RoleRepository, RspamdRepository, SuppressionRepository,
    TlsPolicyRepository, UserRepository, WorkerErrorRepository, WorkerStatusRepository,
};
use iris_policy::PolicyService;
use tokio::sync::broadcast;

/// The domain services + repositories a running server wires in. Absent in the
/// lean foundational `AppState::new` (used by extractor-only tests).
#[derive(Clone)]
pub struct Services {
    pub auth: Arc<AuthService>,
    pub users: Arc<dyn UserRepository>,
    pub api_keys: Arc<dyn iris_core::ApiKeyRepository>,
    pub roles: Arc<dyn RoleRepository>,
    pub audit: Arc<dyn AuditRepository>,
    pub outbound: Arc<dyn OutboundRepository>,
    pub policy: Arc<PolicyService>,
    pub mail: Arc<dyn MailRecordRepository>,
    pub messages: Arc<dyn MessageRepository>,
    pub analytics: Arc<dyn iris_core::AnalyticsRepository>,
    pub warmups: Arc<dyn iris_core::WarmupRepository>,
    pub policy_tests: Arc<dyn iris_core::simulation::PolicyTestRepository>,
    pub ip_health: Arc<dyn iris_core::IpHealthRepository>,
    pub ip_checks: Arc<iris_workers::IpHealthJob>,
    /// Queues of all nodes (spec 014).
    pub queues: Arc<dyn iris_core::QueueRepository>,
    pub queue_moves: Arc<dyn iris_core::QueueMoveRepository>,
    /// Find the message that a complaint is about.
    pub return_address_keys: iris_workers::ReturnAddressKeys,
    /// Stores an event together with the suppression it causes (spec 009).
    pub ingest: Arc<dyn IngestRepository>,
    pub worker_errors: Arc<dyn WorkerErrorRepository>,
    /// Status of the workers of every node (spec 009).
    pub worker_status: Arc<dyn WorkerStatusRepository>,
    pub dkim: Arc<dyn DkimRepository>,
    pub suppressions: Arc<dyn SuppressionRepository>,
    /// The same list, for looking things up in it.
    pub suppression_directory: Arc<dyn iris_core::SuppressionDirectory>,
    pub tls: Arc<dyn TlsPolicyRepository>,
    pub bounces: Arc<dyn BounceRuleRepository>,
    /// The policy per cause of failed deliveries (spec 037).
    pub causes: Arc<dyn iris_core::cause_policy::CausePolicyRepository>,
    /// The setup of sending domains (spec 038).
    pub onboardings: Arc<dyn iris_core::onboarding::OnboardingRepository>,
    pub dsn: Arc<dyn iris_core::repo::DsnRepository>,
    pub dkim_rotations: Arc<dyn iris_core::DkimRotationRepository>,
    pub domain_health: Arc<dyn iris_core::DomainHealthRepository>,
    pub domain_checker: Arc<iris_workers::DomainChecker>,
    pub feedback: Arc<dyn FeedbackRepository>,
    pub dmarc: Arc<dyn DmarcRepository>,
    pub inbound: Arc<dyn InboundRepository>,
    pub rspamd: Arc<dyn RspamdRepository>,
    pub monitoring: Arc<dyn MonitoringRepository>,
    pub mailbox_fetcher: Arc<dyn iris_monitoring::MailboxFetcher>,
    // US7 operations
    pub global_settings: Arc<dyn GlobalSettingsRepository>,
    pub classifications: Arc<dyn ClassificationRepository>,
    pub event_processors: Arc<dyn EventProcessorRepository>,
    pub retention: Arc<dyn RetentionRepository>,
    pub monitor: Arc<dyn MonitorRepository>,
    pub certificates: Arc<dyn CertificateRepository>,
    pub notifications: Arc<dyn NotificationRepository>,
    pub alerts: Arc<dyn iris_core::AlertRepository>,
    pub dashboard: Arc<dyn DashboardRepository>,
    pub mta: Arc<dyn iris_mta::MtaAdapter>,
    pub notifier: Arc<dyn Notifier>,
    /// Hands messages to the mail server (spec 010).
    pub submitter: Arc<dyn iris_mta::Submitter>,
    pub blocklists: Arc<crate::Blocklists>,
    pub integrations: IntegrationSettings,
    /// Where the nodes keep certificates.
    pub certificate_dir: std::path::PathBuf,
    pub cloudflare_api_url: String,
    // US8 injection
    pub injection: Arc<dyn InjectionRepository>,
    pub idempotence: Arc<dyn iris_core::idempotence::IdempotenceStore>,
    /// The address of the injection port, unless injection shares the admin port.
    pub injection_address: Option<String>,
    // 002-cluster-ha: leadership view (config-apply gate + cluster health).
    pub leadership: Arc<dyn iris_cluster::Leadership>,
    /// Fenced config-apply epoch (compare-and-set; research D4).
    pub config_epoch: Arc<dyn iris_cluster::EpochStore>,
    /// Event-buffer + Postgres-liveness probe for /cluster/buffer (T028).
    pub buffer_probe: Arc<dyn crate::buffer::BufferProbe>,
    /// Whether clustering is enabled (false ⇒ single-node permanent-leader shim).
    pub cluster_enabled: bool,
    /// Per-node registry (identity + adopted config epoch) for /cluster/status
    /// drift visibility (003 US1/US2). `None` in single-node mode.
    pub node_registry: Option<Arc<dyn iris_core::NodeRegistryRepository>>,
    /// The database servers, as this node finds them (spec 032).
    pub database: tokio::sync::watch::Receiver<iris_core::database_state::DatabaseState>,
    /// The Valkey cluster, as this node finds it (spec 034).
    pub valkey: tokio::sync::watch::Receiver<iris_core::valkey_state::ValkeyState>,
    /// What the nodes report about their routes (spec 021).
    pub node_services: Arc<dyn iris_core::NodeServicesRepository>,
    pub proxy_routes: Arc<dyn iris_core::ProxyRouteRepository>,
    pub maintenance: Arc<dyn iris_core::MaintenanceRepository>,
    pub deployments: Arc<dyn iris_core::DeploymentRepository>,
    pub traffic: Arc<crate::handlers::maintenance::TrafficCheck>,
    /// Best-effort cluster kick on config publish (003 US1). `None` in single-node
    /// mode or when Valkey is unavailable; the periodic reconcile still converges.
    pub config_kick: Option<Arc<dyn crate::buffer::ConfigKicker>>,
}

impl std::fmt::Debug for Services {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Services").finish_non_exhaustive()
    }
}

/// Application state. Cloneable (cheap: inner `Arc`s / handles).
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Inner>,
    /// Broadcaster for the live SSE event stream (spec FR-050).
    pub events: broadcast::Sender<String>,
}

struct Inner {
    session_secret: String,
    dev_bypass: bool,
    services: Option<Services>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("dev_bypass", &self.inner.dev_bypass)
            .field("has_services", &self.inner.services.is_some())
            .finish_non_exhaustive()
    }
}

impl AppState {
    #[must_use]
    pub fn new(session_secret: String, dev_bypass: bool) -> Self {
        let (events, _) = broadcast::channel(1024);
        Self {
            inner: Arc::new(Inner {
                session_secret,
                dev_bypass,
                services: None,
            }),
            events,
        }
    }

    /// Attach the domain services/repositories (server wiring).
    #[must_use]
    pub fn with_services(session_secret: String, dev_bypass: bool, services: Services) -> Self {
        let (events, _) = broadcast::channel(1024);
        Self {
            inner: Arc::new(Inner {
                session_secret,
                dev_bypass,
                services: Some(services),
            }),
            events,
        }
    }

    #[must_use]
    pub fn session_secret(&self) -> &str {
        &self.inner.session_secret
    }

    #[must_use]
    pub fn dev_bypass(&self) -> bool {
        self.inner.dev_bypass
    }

    /// The wired services, or an internal error if the server was built without
    /// them (a programming error, not reachable in production).
    pub fn services(&self) -> Result<&Services, DomainError> {
        self.inner
            .services
            .as_ref()
            .ok_or_else(|| DomainError::internal("services not configured"))
    }

    /// Publish an event to any connected SSE subscribers (best-effort).
    pub fn publish_event(&self, msg: impl Into<String>) {
        let _ = self.events.send(msg.into());
    }
}
