//! Creates and starts the supervised background workers.

use std::sync::Arc;

use iris_config::Config;
use iris_core::{CertificateRepository, IngestRepository, IntegrationMode};
use iris_db::PgSuppressionSync;
use iris_redis::SuppressionCache;
use iris_secrets::Cipher;
use iris_workers::{
    CertificateFiles, CertificateJob, DsnIngestor, DsnWorker, LeaderOnly, LogIngestor,
    LogStreamWorker, MailEventSink, ProbeJob, ProbeServices, ProxyRoutesJob, SettingsProvider,
    StreamSource, Supervisor, SuppressionSyncWorker,
};

use crate::redis::{self, DSN_STREAM, MAIL_STREAM, STREAM_GROUP};

/// Consumer name of a single-node deployment that configures none.
const DEFAULT_CONSUMER: &str = "iris-1";

/// Bridges ingested mail-record events to the SSE broadcast topic.
struct SseMailSink {
    events: tokio::sync::broadcast::Sender<String>,
}

impl MailEventSink for SseMailSink {
    fn publish(&self, json: String) {
        let _ = self.events.send(json);
    }
}

/// This node's name within the consumer group. Nodes must not share one, so an
/// unset name defaults to the node id in cluster mode.
fn consumer_name(cfg: &Config) -> String {
    let configured = cfg.data.redis.consumer_name.trim();
    let node_id = cfg.cluster.node_id.trim();
    if !configured.is_empty() {
        configured.to_string()
    } else if cfg.cluster.enabled && !node_id.is_empty() {
        node_id.to_string()
    } else {
        DEFAULT_CONSUMER.to_string()
    }
}

/// The name this node's workers are listed under.
pub fn status_node_id(cfg: &Config) -> String {
    let node_id = cfg.cluster.node_id.trim();
    if cfg.cluster.enabled && !node_id.is_empty() {
        node_id.to_string()
    } else {
        iris_core::proxy_route::SINGLE_NODE.to_string()
    }
}

/// Every node looks after its own KumoMTA, whoever is the leader.
pub fn spawn_queues(
    cfg: &Config,
    supervisor: &Supervisor,
    repo: Arc<dyn iris_core::NodeQueueRepository>,
    mta: Arc<dyn iris_mta::MtaAdapter>,
) {
    let node_id = status_node_id(cfg);
    let leader = Arc::new(iris_cluster::PermanentLeader::new(node_id.clone()));
    let (job, report) = iris_workers::queue_jobs(repo, mta, node_id);
    supervisor.spawn(Arc::new(LeaderOnly::new(Arc::new(job), leader.clone())));
    supervisor.spawn(Arc::new(LeaderOnly::new(Arc::new(report), leader)));
}

/// Every node looks after its own routes (spec 021).
pub fn spawn_proxy_routes(cfg: &Config, supervisor: &Supervisor, pool: &sqlx::PgPool) {
    let node_id = status_node_id(cfg);
    let nodes = || Arc::new(iris_db::PgNodeRegistryRepository::new(pool.clone())) as _;
    let job = Arc::new(ProxyRoutesJob::new(
        node_id.clone(),
        Arc::new(iris_db::PgOutboundRepository::new(pool.clone())),
        Arc::new(iris_db::PgConfigStateRepository::new(pool.clone())),
        cfg.cluster.enabled.then(nodes),
        Arc::new(iris_db::PgProxyRouteRepository::new(pool.clone())),
    ));
    let everywhere = Arc::new(iris_cluster::PermanentLeader::new(node_id));
    supervisor.spawn(Arc::new(LeaderOnly::new(job, everywhere)));
}

/// Reports whether KumoMTA and rspamd work on this node.
pub fn spawn_node_services(
    cfg: &Config,
    supervisor: &Supervisor,
    pool: &sqlx::PgPool,
    mta: Arc<dyn iris_mta::MtaAdapter>,
) {
    let node_id = status_node_id(cfg);
    let repo = Arc::new(iris_db::PgNodeServicesRepository::new(pool.clone()));
    let rspamd = if cfg.rspamd.stub {
        ""
    } else {
        &cfg.rspamd.base_url
    };
    let job = iris_workers::NodeServicesJob::new(node_id.clone(), mta, rspamd, repo);
    let everywhere = Arc::new(iris_cluster::PermanentLeader::new(node_id));
    supervisor.spawn(Arc::new(LeaderOnly::new(Arc::new(job), everywhere)));
}

/// Every node looks at the Valkey cluster; the leader balances it (spec 034).
pub fn spawn_valkey(
    cfg: &Config,
    supervisor: &Supervisor,
    leadership: Arc<dyn iris_cluster::Leadership>,
) -> tokio::sync::watch::Receiver<iris_core::valkey_state::ValkeyState> {
    let (job, state) = iris_workers::ValkeyJob::new(redis::cluster_nodes(cfg), leadership);
    if cfg.data.redis.cluster {
        let everywhere = Arc::new(iris_cluster::PermanentLeader::new(status_node_id(cfg)));
        supervisor.spawn(Arc::new(LeaderOnly::new(Arc::new(job), everywhere)));
    }
    state
}

/// Each source has its own connection because its reads block.
fn source(cfg: &Config, stream: &str) -> StreamSource {
    StreamSource::new(redis::handle(cfg), stream, STREAM_GROUP, consumer_name(cfg))
}

/// Ingest KumoMTA logs from Redis into `mail_records` and the live event feed.
pub fn spawn_log_stream(
    cfg: &Config,
    supervisor: &Supervisor,
    repo: Arc<dyn IngestRepository>,
    settings: Arc<SettingsProvider>,
    events: tokio::sync::broadcast::Sender<String>,
) {
    let sink: Arc<dyn MailEventSink> = Arc::new(SseMailSink { events });
    let ingestor = LogIngestor::new(repo, settings).with_events(sink);
    supervisor.spawn(Arc::new(LogStreamWorker::new(
        source(cfg, MAIL_STREAM),
        ingestor,
    )));
}

/// Operator-set (spec 004 FR-008), the same value kumod signs with. It is never stored
/// in the configuration nor rendered into the policy.
fn verp_secret() -> Option<String> {
    std::env::var("IRIS_VERP_SECRET")
        .ok()
        .filter(|s| !s.is_empty())
}

/// Recognises return addresses that were signed with the secret of the cluster (spec 026) or,
/// if the configuration file turns that on, with `IRIS_VERP_SECRET`.
pub fn return_address_keys(
    cfg: &Config,
    secrets: Arc<dyn iris_core::ReturnAddressSecretRepository>,
    cipher: iris_secrets::Cipher,
) -> iris_workers::ReturnAddressKeys {
    let configured = cfg.verp.enabled.then(verp_secret).flatten();
    if cfg.verp.enabled && configured.is_none() {
        tracing::error!(
            "verp is enabled but IRIS_VERP_SECRET is not set: bounces of mail signed with it \
             are recorded but suppress nobody, because they could be forged"
        );
    }
    let len = usize::from(cfg.verp.hmac_len);
    let key = configured.map(|secret| iris_core::VerpKey::new(secret, len));
    iris_workers::ReturnAddressKeys::configured(key).with_stored(secrets, cipher)
}

/// Ingest bounce messages (spec 004 US1), and the DMARC reports and complaints that arrive
/// with them. They suppress only with a return address
/// that was signed here, and only the recipient of the signed message;
/// anything else could be forged, and is just recorded.
pub fn spawn_dsn(
    cfg: &Config,
    supervisor: &Supervisor,
    repo: Arc<dyn IngestRepository>,
    settings: Arc<SettingsProvider>,
    keys: iris_workers::ReturnAddressKeys,
    dmarc: Arc<dyn iris_core::DmarcRepository>,
    complaints: iris_workers::FblIngestor,
) {
    let ingestor = DsnIngestor::new(repo, settings)
        .with_keys(keys)
        .with_dmarc_reports(dmarc)
        .with_complaints(complaints);
    supervisor.spawn(Arc::new(DsnWorker::new(source(cfg, DSN_STREAM), ingestor)));
}

/// Keep the SMTP-time suppression lookup equal to the durable list (spec 009).
pub fn spawn_suppression_sync(
    supervisor: &Supervisor,
    pool: sqlx::PgPool,
    cache: SuppressionCache,
) {
    let sync = PgSuppressionSync::new(pool, cache);
    supervisor.spawn(Arc::new(SuppressionSyncWorker::new(Arc::new(sync))));
}

/// Mail inbox probes and look for them (spec 010 US2). One node does it.
pub fn spawn_probes(
    supervisor: &Supervisor,
    services: ProbeServices,
    leadership: Arc<dyn iris_cluster::Leadership>,
) {
    let job = Arc::new(ProbeJob::new(services));
    supervisor.spawn(Arc::new(LeaderOnly::new(job, leadership)));
}

/// Check the sending domains and end key rotations (spec 018): one node does it, but every
/// node deletes its own old key files.
pub fn spawn_domains(
    cfg: &Config,
    supervisor: &Supervisor,
    checker: Arc<iris_workers::DomainChecker>,
    rotations: Arc<dyn iris_core::DkimRotationRepository>,
    applied: Arc<dyn iris_core::ConfigStateRepository>,
    leadership: Arc<dyn iris_cluster::Leadership>,
) {
    let checks = Arc::new(iris_workers::DomainHealthJob::new(checker));
    supervisor.spawn(Arc::new(LeaderOnly::new(checks, leadership.clone())));
    let retire = Arc::new(iris_workers::RetireKeysJob::new(rotations.clone(), applied));
    supervisor.spawn(Arc::new(LeaderOnly::new(retire, leadership)));
    let policy = cfg.kumomta.config_path.clone().into();
    let files = Arc::new(iris_workers::KeyFilesJob::new(rotations, policy));
    let everywhere = Arc::new(iris_cluster::PermanentLeader::new(status_node_id(cfg)));
    supervisor.spawn(Arc::new(LeaderOnly::new(files, everywhere)));
}

/// Check the sending addresses and move their warm-ups on (specs 015 and 016).
pub fn spawn_sending_ips(
    supervisor: &Supervisor,
    checks: Arc<iris_workers::IpHealthJob>,
    warmup: iris_workers::WarmupJob,
    leadership: Arc<dyn iris_cluster::Leadership>,
) {
    supervisor.spawn(Arc::new(LeaderOnly::new(checks, leadership.clone())));
    supervisor.spawn(Arc::new(LeaderOnly::new(Arc::new(warmup), leadership)));
}

/// Obtain certificates on one node and install them on every node (spec 010 US3).
pub fn spawn_certificates(
    cfg: &Config,
    supervisor: &Supervisor,
    repo: Arc<dyn CertificateRepository>,
    cipher: impl Fn() -> anyhow::Result<Cipher>,
    leadership: Arc<dyn iris_cluster::Leadership>,
) -> anyhow::Result<()> {
    // With an account and a DNS provider, which can be added at any time.
    let mode = cfg
        .integration_settings()
        .certificates_status(true, true)
        .mode;
    if mode == IntegrationMode::Disabled {
        return Ok(());
    }
    let simulated = mode == IntegrationMode::Simulated;
    let job = CertificateJob::new(
        repo.clone(),
        Arc::new(crate::integrations::authority(cfg)?),
        crate::integrations::dns_providers(cfg),
        cipher()?,
        simulated,
    );
    supervisor.spawn(Arc::new(LeaderOnly::new(Arc::new(job), leadership)));
    if !simulated {
        let dir = &cfg.integrations.certificate_dir;
        supervisor.spawn(Arc::new(CertificateFiles::new(repo, cipher()?, dir)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_of_a_cluster_get_different_consumer_names() {
        let mut cfg = Config::default();
        cfg.cluster.node_id = "node-b".into();
        assert_eq!(consumer_name(&cfg), "iris-1", "single node");
        cfg.cluster.enabled = true;
        assert_eq!(consumer_name(&cfg), "node-b");
        cfg.data.redis.consumer_name = "custom".into();
        assert_eq!(consumer_name(&cfg), "custom");
    }
}
