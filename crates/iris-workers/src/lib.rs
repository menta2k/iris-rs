//! `iris-workers` — supervised background tasks (the stream consumers and
//! schedulers). The [`Supervisor`] runs each [`Worker`] and restarts it with a
//! growing delay; failures are recorded to a [`WorkerErrorSink`]
//! (spec FR-045, SC-009). Concrete workers land per user story (US3+).

pub mod alerts;
pub mod cert_files;
pub mod certificates;
pub mod check_dns;
pub mod config_reconcile;
mod deployment;
pub mod dkim_rotation;
pub mod dmarc;
pub mod domain_health;
pub mod dsn;
pub mod errlog;
pub mod fbl;
pub mod ip_health;
pub mod leader_only;
pub mod log_stream;
pub mod monitoring;
pub mod node_services;
pub mod proxy_routes;
pub mod queues;
pub mod retention;
pub mod return_address;
pub mod rspamd;
pub mod settings;
pub mod statistics;
pub mod status;
pub mod stream_loop;
pub mod supervisor;
pub mod suppression_sync;
pub mod valkey;
pub mod warmup;

pub use alerts::{AlertSenderJob, AlertsJob};
pub use cert_files::CertificateFiles;
pub use certificates::{CertificateJob, DnsProviders};
pub use config_reconcile::{
    ConfigReconciler, DkimMaterializer, InjectionCredentialMaterializer, WebhookSecretMaterializer,
};
// The trait moved to iris-core (shared by the reconcile worker and the standalone
// apply path); keep re-exporting it here for callers that used iris_workers::SecretMaterializer.
pub use check_dns::CheckDns;
pub use deployment::DeploymentJob;
pub use dkim_rotation::{old_key_users, KeyFilesJob, RetireKeysJob};
pub use dmarc::{DmarcIngestor, DmarcWorker};
pub use domain_health::{DomainChecker, DomainHealthJob};
pub use dsn::{DsnIngestor, DsnOutcome, DsnWorker};
pub use errlog::DbErrorSink;
pub use fbl::{FblIngestor, FblOutcome};
pub use ip_health::IpHealthJob;
pub use iris_core::SecretMaterializer;
pub use leader_only::{Job, LeaderOnly};
pub use log_stream::{LogIngestor, LogStreamWorker, MailEventSink};
pub use monitoring::{ProbeJob, ProbeServices};
pub use node_services::NodeServicesJob;
pub use proxy_routes::ProxyRoutesJob;
pub use queues::{queue_jobs, QueueJob, QueueReportJob};
pub use retention::RetentionJob;
pub use return_address::{ReturnAddressKeys, ReturnAddressMaterializer};
pub use rspamd::{RspamdIngestor, RspamdWorker};
pub use settings::SettingsProvider;
pub use statistics::StatisticsJob;
pub use status::StatusPublisher;
pub use stream_loop::StreamSource;
pub use supervisor::{
    Supervisor, TracingSink, Worker, WorkerContext, WorkerErrorSink, WorkerRegistry,
    WorkerSnapshot, WorkerState,
};
pub use suppression_sync::SuppressionSyncWorker;
pub use valkey::{ValkeyCluster, ValkeyJob};
pub use warmup::{applied_warmups, limit_parts, signals as warmup_signals, WarmupJob};
