//! `iris-core` — shared domain types for iris-rs: errors, the permission
//! vocabulary, value types, repository traits, and the `ConfigSnapshot`.
//! Transport- and storage-agnostic by design (constitution Principle VI).

pub mod deliverability;
pub mod entity;
pub mod error;
pub mod logrecord;
pub mod model;
pub mod notify;
pub mod permission;
pub mod repo;
pub mod snapshot;

pub use entity::{
    AcmeCertificate, AutomationRule, BounceRule, DeliveryBlueprint, DkimDomain, DmarcRecord,
    DmarcReport, DsnMessage, EventProcessor, FeedbackLoop, FeedbackReport, GlobalSettings,
    InboundRoute, InjectionCredential, Listener, MailRecord, MonitorSettings, MonitoringAccount, MonitoringProbe,
    ProbeEvent, RetentionPolicy, RoutingRule, RspamdResult, SubjectClassification, SuppressionEntry,
    TlsPolicy, Vmta, VmtaGroup, VmtaGroupMember, WarmupSchedule, WorkerError,
};
pub use deliverability::{
    classification_suppresses, classify_bounce, decode_verp, decompress_report, parse_arf,
    parse_dmarc_xml, ArfReport,
};
pub use error::{DomainError, DomainResult, ErrorKind};
pub use logrecord::{is_hard_bounce, parse_record};
pub use model::{Email, Page, Pagination};
pub use notify::{Notifier, StubNotifier};
pub use permission::{builtin_role_permissions, role, Permission, PermissionSet};
pub use repo::{
    AcmeRepository, AppliedConfig, AuditRecord, AuditRepository, BounceRuleRepository,
    ClassificationRepository, ConfigStateRepository, DashboardRepository, DashboardSummary,
    DkimRepository, DmarcRepository, EventProcessorRepository, FeedbackRepository,
    GlobalSettingsRepository, InboundRepository, MailRecordFilter, MailRecordRepository,
    InjectionRepository, MonitorRepository, MonitoringRepository, NewAuditEntry, NewAutomationRule, NewBlueprint,
    NewDkimDomain, NewInboundRoute, NewListener, NewMailRecord, NewMonitoringAccount,
    NewInjectionCredential, NewRoutingRule, NewSuppression, NewUser, NewVmta, NewVmtaGroup, NewWarmupSchedule,
    OutboundRepository, RetentionRepository, RoleRecord, RoleRepository, RspamdRepository,
    SuppressionRepository, Suppressor, TlsPolicyRepository, UserCredentials, UserRecord,
    UserRepository, UserUpdate, WorkerErrorRepository,
};
pub use snapshot::{
    ConfigSnapshot, DkimSigner, InboundRouteEntry, RenderedPolicy, ResolvedGlobalSettings,
    TlsPolicyEntry,
};
