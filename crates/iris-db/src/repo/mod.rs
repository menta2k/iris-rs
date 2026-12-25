//! sqlx implementations of the `iris-core` repository traits.

mod audit;
mod cluster;
mod deliverability;
mod inbound;
mod injection;
mod mail;
mod monitoring;
mod operations;
mod outbound;
mod role;
mod user;
mod worker_error;

pub use audit::PgAuditRepository;
pub use cluster::PgNodeRegistryRepository;
pub use deliverability::{
    PgBounceRepository, PgDkimRepository, PgDmarcRepository, PgFeedbackRepository,
    PgSuppressionRepository, PgTlsPolicyRepository,
};
pub use inbound::{PgInboundRepository, PgRspamdRepository};
pub use injection::PgInjectionRepository;
pub use mail::PgMailRepository;
pub use monitoring::PgMonitoringRepository;
pub use operations::{
    PgAcmeRepository, PgClassificationRepository, PgDashboardRepository,
    PgEventProcessorRepository, PgGlobalSettingsRepository, PgMonitorRepository,
    PgRetentionRepository,
};
pub use outbound::{PgConfigStateRepository, PgOutboundRepository};
pub use role::PgRoleRepository;
pub use user::PgUserRepository;
pub use worker_error::PgWorkerErrorRepository;

use iris_core::DomainError;

/// Map a sqlx error to a domain error, surfacing unique-constraint violations
/// as `Conflict` and missing rows handled by callers.
pub(crate) fn map_sqlx(e: sqlx::Error) -> DomainError {
    if let sqlx::Error::Database(db) = &e {
        if db.is_unique_violation() {
            return DomainError::conflict(db.message().to_string());
        }
    }
    DomainError::dependency(format!("database: {e}"))
}
