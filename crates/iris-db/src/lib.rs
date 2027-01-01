//! `iris-db` — PostgreSQL/TimescaleDB access: the connection pool, the embedded
//! migration runner, and sqlx implementations of the `iris-core` repository
//! traits (added per user story).

use std::time::Duration;

use iris_core::DomainError;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;

pub mod epoch;
pub mod follow;
pub mod repo;
pub mod switch;

pub use epoch::PgEpochStore;

pub use repo::{
    PgAlertConditions, PgAlertRepository, PgAnalyticsRepository, PgApiKeyRepository,
    PgAuditRepository, PgBounceRuleRepository, PgCausePolicyRepository, PgCertificateRepository,
    PgClassificationRepository, PgConfigCatalogRepository, PgConfigStateRepository,
    PgDashboardRepository, PgDeploymentRepository, PgDkimRepository, PgDkimRotationRepository,
    PgDmarcRepository, PgDomainHealthRepository, PgDsnRepository, PgEventProcessorRepository,
    PgFeedbackRepository, PgGlobalSettingsRepository, PgInboundRepository, PgIngestRepository,
    PgInjectionRepository, PgIpHealthRepository, PgMailRepository, PgMessageRepository,
    PgMonitorRepository, PgMonitoringRepository, PgNodeRegistryRepository,
    PgNodeServicesRepository, PgNotificationRepository, PgOnboardingRepository,
    PgOutboundRepository, PgPolicyTestRepository, PgProxyRouteRepository, PgQueueMoveRepository,
    PgQueueRepository, PgRetentionRepository, PgReturnAddressSecretRepository, PgRoleRepository,
    PgRspamdRepository, PgSuppressionRepository, PgSuppressionSync, PgTlsPolicyRepository,
    PgUserRepository, PgWarmupRepository, PgWorkerErrorRepository, PgWorkerStatusRepository,
};

/// The embedded SQL migrations (applied on startup when configured).
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// Build a Postgres connection pool.
///
/// # Errors
/// Returns a dependency error if the pool cannot be created.
pub async fn connect(
    dsn: &str,
    max_conns: u32,
    min_conns: u32,
    max_lifetime: Duration,
) -> Result<PgPool, DomainError> {
    let options = dsn
        .parse()
        .map_err(|e| DomainError::dependency(format!("database connect: {e}")))?;
    connect_to(options, max_conns, min_conns, max_lifetime).await
}

/// [`connect`], to a server that is known already.
///
/// # Errors
/// Returns a dependency error if the pool cannot be created.
pub async fn connect_to(
    options: PgConnectOptions,
    max_conns: u32,
    min_conns: u32,
    max_lifetime: Duration,
) -> Result<PgPool, DomainError> {
    PgPoolOptions::new()
        .max_connections(max_conns)
        .min_connections(min_conns)
        .max_lifetime(Some(max_lifetime))
        .connect_with(options)
        .await
        .map_err(|e| DomainError::dependency(format!("database connect: {e}")))
}

/// Apply all pending embedded migrations.
///
/// # Errors
/// Returns a dependency error if migration fails.
pub async fn run_migrations(pool: &PgPool) -> Result<(), DomainError> {
    MIGRATOR
        .run(pool)
        .await
        .map_err(|e| DomainError::dependency(format!("run migrations: {e}")))?;
    tracing::info!("database migrations applied");
    Ok(())
}
