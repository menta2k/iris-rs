//! sqlx implementations of the `iris-core` repository traits.

mod admin_search;
mod alert_conditions;
mod alerts;
mod analytics;
mod api_keys;
mod audit;
mod bounce_rule;
mod cause_effect;
mod causes;
mod certificates;
mod cluster;
mod config_catalog;
mod config_restore;
mod config_versions;
mod dashboard;
mod deliverability;
mod deployment;
mod dkim_rotation;
mod dmarc_stats;
mod domain_health;
mod inbound;
mod ingest;
mod injection;
mod ip_health;
mod mail;
mod mail_list;
mod message_facts;
mod messages;
mod monitoring;
mod node_services;
mod notifications;
mod onboarding;
mod operations;
mod outbound;
mod policy_tests;
mod proxy_routes;
mod queue_moves;
mod queues;
mod retention;
mod return_address;
mod role;
mod suppression;
mod suppression_directory;
mod suppression_sync;
mod user;
mod warmup;
mod worker_error;
mod worker_status;

pub use alert_conditions::PgAlertConditions;
pub use alerts::PgAlertRepository;
pub use analytics::PgAnalyticsRepository;
pub use api_keys::PgApiKeyRepository;
pub use audit::PgAuditRepository;
pub use bounce_rule::PgBounceRuleRepository;
pub use causes::PgCausePolicyRepository;
pub use certificates::PgCertificateRepository;
pub use cluster::PgNodeRegistryRepository;
pub use config_catalog::PgConfigCatalogRepository;
pub use config_versions::PgConfigStateRepository;
pub use dashboard::PgDashboardRepository;
pub use deliverability::{
    PgDkimRepository, PgDmarcRepository, PgDsnRepository, PgFeedbackRepository,
    PgTlsPolicyRepository,
};
pub use deployment::PgDeploymentRepository;
pub use dkim_rotation::PgDkimRotationRepository;
pub use domain_health::PgDomainHealthRepository;
pub use inbound::{PgInboundRepository, PgRspamdRepository};
pub use ingest::PgIngestRepository;
pub use injection::PgInjectionRepository;
pub use ip_health::PgIpHealthRepository;
pub use mail::PgMailRepository;
pub use messages::PgMessageRepository;
pub use monitoring::PgMonitoringRepository;
pub use node_services::PgNodeServicesRepository;
pub use notifications::PgNotificationRepository;
pub use onboarding::PgOnboardingRepository;
pub use operations::{
    PgClassificationRepository, PgEventProcessorRepository, PgGlobalSettingsRepository,
    PgMonitorRepository,
};
pub use outbound::PgOutboundRepository;
pub use policy_tests::PgPolicyTestRepository;
pub use proxy_routes::PgProxyRouteRepository;
pub use queue_moves::PgQueueMoveRepository;
pub use queues::PgQueueRepository;
pub use retention::PgRetentionRepository;
pub use return_address::PgReturnAddressSecretRepository;
pub use role::PgRoleRepository;
pub use suppression::PgSuppressionRepository;
pub use suppression_sync::PgSuppressionSync;
pub use user::PgUserRepository;
pub use warmup::PgWarmupRepository;
pub use worker_error::PgWorkerErrorRepository;
pub use worker_status::PgWorkerStatusRepository;

use iris_core::DomainError;

/// SQLSTATEs (or classes) of a value that can never be stored, so retrying is
/// useless: data exception, limit exceeded, NOT NULL and CHECK violation.
const UNSTORABLE: [&str; 4] = ["22", "54", "23502", "23514"];

pub(crate) fn is_foreign_key_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.is_foreign_key_violation())
}

/// Map a sqlx error to a domain error, surfacing unique-constraint violations
/// as `Conflict`, unstorable values as `Validation`, and missing rows handled
/// by callers.
pub(crate) fn map_sqlx(e: sqlx::Error) -> DomainError {
    if let sqlx::Error::Database(db) = &e {
        if db.is_unique_violation() {
            return DomainError::conflict(db.message().to_string());
        }
        if db
            .code()
            .is_some_and(|code| UNSTORABLE.iter().any(|c| code.starts_with(c)))
        {
            return DomainError::validation(format!("database: {}", db.message()));
        }
    }
    DomainError::dependency(format!("database: {e}"))
}
