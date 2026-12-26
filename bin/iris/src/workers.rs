//! Creates and starts the supervised background workers.

use std::sync::Arc;

use iris_config::Config;
use iris_core::IngestRepository;
use iris_db::PgSuppressionSync;
use iris_redis::SuppressionCache;
use iris_workers::{
    DsnIngestor, DsnWorker, LogIngestor, LogStreamWorker, MailEventSink, SettingsProvider,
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
        "local".to_string()
    }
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

/// Ingest bounce messages (spec 004 US1). With VERP enabled, a bounce whose
/// return-path does not verify against the secret is recorded but never
/// suppresses (SC-002); with VERP disabled, the legacy recipient-embedded decode
/// is used.
pub fn spawn_dsn(
    cfg: &Config,
    supervisor: &Supervisor,
    repo: Arc<dyn IngestRepository>,
    settings: Arc<SettingsProvider>,
) {
    let mut ingestor = DsnIngestor::new(repo, settings);
    // The VERP authenticator key is operator-set (FR-008): iris reads it from its
    // own environment to VERIFY incoming bounce return-paths — the same key kumod
    // reads from `IRIS_VERP_SECRET` to GENERATE them. It is never stored in config
    // nor rendered into the policy. Absent key with VERP enabled => bounces are
    // still processed, but the forged-bounce check is off (logged).
    let verp_secret = std::env::var("IRIS_VERP_SECRET")
        .ok()
        .filter(|s| !s.is_empty());
    if cfg.verp.enabled {
        match verp_secret {
            Some(secret) => {
                ingestor = ingestor.with_verp_secret(secret, usize::from(cfg.verp.hmac_len));
            }
            None => tracing::warn!(
                "verp enabled but IRIS_VERP_SECRET is unset; bounce-authenticator \
                 verification is disabled (forged bounces will not be rejected)"
            ),
        }
    }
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
