//! `iris-core` — shared domain types for iris-rs: errors, the permission
//! vocabulary, value types, repository traits, and the `ConfigSnapshot`.
//! Transport- and storage-agnostic by design (constitution Principle VI).

pub mod alert;
mod alert_repo;
pub mod analytics;
pub mod api_key;
pub mod bounce_fault;
pub mod bounce_rule;
pub mod cause;
pub mod cause_policy;
pub mod certificate;
pub mod config_history;
pub mod database_state;
pub mod deliverability;
pub mod deployment;
pub mod dkim_rotation;
pub mod dmarc_mail;
pub mod dmarc_stats;
pub mod dns_servers;
pub mod domain_health;
mod domain_name;
pub mod effective_limits;
pub mod egress;
pub mod entity;
pub mod error;
pub mod idempotence;
pub mod integration;
pub mod investigation;
pub mod ip_health;
pub mod lmtp;
pub mod logrecord;
pub mod message_event;
pub mod message_facts;
pub mod message_filter;
pub mod model;
pub mod node_services;
pub mod notification;
pub mod notify;
pub mod onboarding;
pub mod onboarding_steps;
pub mod permission;
pub mod probe;
pub mod provider;
pub mod proxy_route;
pub mod queue;
pub mod queue_move;
pub mod repo;
pub mod retention;
pub mod return_address;
pub mod simulation;
pub mod snapshot;
pub mod suppression_import;
pub mod suppression_list;
pub mod valkey_state;
pub mod vmta_address;
pub mod warmup;
pub mod worker_status;

pub use alert_repo::{AlertConditions, AlertRepository, AlertSummary, Delivery, IncidentFilter};
pub use analytics::{
    AnalyticsRepository, Counts, Dimension, Period, Rates, Reason, StatKind, StatsFilter,
    StatsTable, TimelinePoint,
};
pub use api_key::ApiKeyRepository;
pub use bounce_fault::{bounce_fault, dsn_failure_text, dsn_is_final_failure, BounceFault};
pub use bounce_rule::{BounceRule, BounceRuleRepository};
pub use certificate::{
    certificate_paths, AcmeAccount, Certificate, CertificateRepository, ClaimRule,
    DnsProviderRecord, StoredCertificate, MAX_CERTIFICATE_ERROR_CHARS,
};
pub use config_history::{
    is_masked, mask_credentials, mask_strings, revision_changed, stored_snapshot, AppliedVersion,
    ApplyLock, CatalogCredential, CatalogDkim, CatalogInbound, ConfigCatalog,
    ConfigCatalogRepository, ConfigHistoryRepository, ConfigVersion, ConfigVersionInfo,
    RestoreChange, RestoreDecision, Revision, SavedVersion, VersionId, KEPT_VERSIONS,
    MAX_NOTE_CHARS,
};
pub use deliverability::{
    classify_bounce, complaint_return_paths, decode_verp, decompress_report,
    encode_verp_return_path, is_complaint, parse_arf, parse_dmarc_xml, parse_final_recipient,
    verify_verp_return_path, ArfReport, VerpKey, VERP_DEFAULT_HMAC_LEN,
};
pub use deployment::{DeploymentRepository, MaintenanceRepository};
pub use dkim_rotation::DkimRotationRepository;
pub use domain_health::DomainHealthRepository;
pub use domain_name::is_valid_domain;
pub use egress::{fnv1a_64, pin_egress_source};
pub use entity::{
    AutomationRule, ClusterNode, DeliveryBlueprint, DkimDomain, DmarcRecord, DmarcReport,
    DsnMessage, EventProcessor, FeedbackLoop, FeedbackReport, GlobalSettings, InboundRoute,
    InjectionCredential, Listener, MailRecord, MonitorSettings, MonitoringAccount,
    NodeRegistration, ProbeEvent, RetentionPolicy, RoutingRule, RspamdResult,
    SubjectClassification, SuppressionEntry, TlsPolicy, Vmta, VmtaGroup, VmtaGroupMember,
    WorkerError,
};
pub use error::{DomainError, DomainResult, ErrorKind};
pub use integration::{
    IntegrationMode, IntegrationSetting, IntegrationSettings, IntegrationStatus,
};
pub use ip_health::{IpHealthRepository, IpListing};
pub use logrecord::{is_delivery, is_expiration, is_hard_bounce, parse_record};
pub use message_event::{
    event_key, is_final, message_created_at, EntryKind, MessageEntry, MessagePage, MessageQuery,
    MessageRepository, MessageSummary, MessageTimeline, StorageEstimate,
};
pub use model::{Email, Page, Pagination};
pub use node_services::NodeServicesRepository;
pub use notification::{NewNotificationChannel, NotificationChannel, NotificationRepository};
pub use notify::{Destination, Notification, Notifier};
pub use permission::{builtin_role_permissions, role, Permission, PermissionSet};
pub use probe::{MonitoringProbe, MonitoringRepository, ProbeStep};
pub use provider::Provider;
pub use proxy_route::ProxyRouteRepository;
pub use queue::{NodeQueueRepository, QueueName, QueueRepository};
pub use queue_move::QueueMoveRepository;
pub use repo::{
    AppliedConfig, AuditRecord, AuditRepository, ClassificationRepository, ConfigStateRepository,
    DashboardRepository, DashboardSummary, DkimRepository, DmarcRepository,
    EventProcessorRepository, FeedbackRepository, GlobalSettingsRepository, InboundRepository,
    IngestEffect, IngestOutcome, IngestRepository, InjectionRepository, MailRecordFilter,
    MailRecordRepository, MonitorRepository, NewAuditEntry, NewAutomationRule, NewBlueprint,
    NewDkimDomain, NewDsn, NewFeedbackReport, NewInboundRoute, NewInjectionCredential, NewListener,
    NewMailRecord, NewMonitoringAccount, NewRoutingRule, NewSuppression, NewUser, NewVmta,
    NewVmtaGroup, NodeRegistryRepository, OutboundRepository, RoleRecord, RoleRepository,
    RspamdRepository, SuppressionProjection, SuppressionRepository, TlsPolicyRepository,
    UserCredentials, UserRecord, UserRepository, UserUpdate, WorkerErrorRepository,
    SUPPRESSION_SOURCE_MANUAL,
};
pub use retention::{
    check_retention, RetentionRepository, RetentionResult, RetentionState, MAX_RETENTION_DAYS,
    MIN_AUDIT_DAYS, RETENTION_TABLES,
};
pub use return_address::ReturnAddressSecretRepository;
pub use snapshot::{
    BounceDomainMapping, ConfigSnapshot, DkimSigner, EgressPathTuning, InboundRouteEntry,
    LogTransport, NodeIdentity, RenderedPolicy, ResolvedGlobalSettings, ScanEnrichment,
    SecretMaterializer, ShapingSettings, TlsPolicyEntry, VerpSettings, WarmupSource,
    CURRENT_POLICY_FORMAT,
};
pub use suppression_import::check_address;
pub use suppression_list::{SuppressionDirectory, SuppressionFilter};
pub use warmup::{WarmupLimits, WarmupRepository, WarmupSchedule, WarmupStatus};
pub use worker_status::{WorkerStatus, WorkerStatusRepository, MAX_WORKER_ERROR_CHARS};
