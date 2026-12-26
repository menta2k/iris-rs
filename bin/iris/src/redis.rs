//! Everything in the binary that talks to Redis/Valkey: connection settings and
//! the small adapters the API needs.

use std::time::Duration;

use iris_config::Config;
use iris_core::{DomainError, DomainResult};
use iris_redis::RedisHandle;

/// The stream KumoMTA log records arrive on.
pub const MAIL_STREAM: &str = "iris.mail.events";
/// The stream bounce messages (DSNs) arrive on.
pub const DSN_STREAM: &str = "iris.dsn.events";
/// The consumer group shared by all Iris nodes.
pub const STREAM_GROUP: &str = "iris";

/// A new lazily connected handle, honouring the configured mode: single-node
/// (default), or cluster when `data.redis.cluster` is set.
///
/// Clones share one connection. A caller that blocks on a read must use a handle
/// of its own, because the read holds up every other command on the connection.
pub fn handle(cfg: &Config) -> RedisHandle {
    if cfg.data.redis.cluster {
        RedisHandle::cluster(cluster_nodes(cfg))
    } else {
        RedisHandle::single(url(cfg))
    }
}

/// The connection URL for single-node mode.
pub fn url(cfg: &Config) -> String {
    let r = &cfg.data.redis;
    if !cfg.kumomta.log_stream_redis_url.is_empty() {
        return cfg.kumomta.log_stream_redis_url.clone();
    }
    if r.password.is_empty() {
        format!("redis://{}/{}", r.addr, r.db)
    } else {
        format!("redis://:{}@{}/{}", r.password, r.addr, r.db)
    }
}

/// Build the seed node URLs for cluster mode: `addr` is a comma-separated list
/// of `host:port` entries. Cluster uses a single keyspace (db 0), so no db
/// suffix is appended.
pub fn cluster_nodes(cfg: &Config) -> Vec<String> {
    let r = &cfg.data.redis;
    r.addr
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|host| {
            if r.password.is_empty() {
                format!("redis://{host}")
            } else {
                format!("redis://:{}@{host}", r.password)
            }
        })
        .collect()
}

/// Event-buffer probe (T028): Postgres liveness + the primary ingest stream's
/// pending (unacked) depth. Best-effort — any failure reads as unreachable/zero.
pub struct ClusterBufferProbe {
    pub redis: RedisHandle,
    pub pool: sqlx::PgPool,
}

#[async_trait::async_trait]
impl iris_api::BufferProbe for ClusterBufferProbe {
    async fn streams(&self) -> DomainResult<Vec<iris_api::StreamStatus>> {
        let read = async {
            let conn = self.redis.get().await?;
            let mut found = Vec::with_capacity(STREAMS.len());
            for stream in STREAMS {
                let s = iris_redis::streams::stats(&conn, stream, STREAM_GROUP).await?;
                found.push(iris_api::StreamStatus {
                    stream: stream.to_string(),
                    waiting: s.waiting,
                    unacknowledged: s.unacknowledged,
                    oldest_age_secs: s.oldest_age_secs,
                    dead_lettered: s.dead_lettered,
                });
            }
            Ok(found)
        };
        tokio::time::timeout(STREAMS_TIMEOUT, read)
            .await
            .unwrap_or_else(|_| Err(DomainError::dependency("redis: timed out")))
    }

    async fn status(&self) -> iris_api::BufferStatus {
        let postgres_reachable = sqlx::query("SELECT 1").execute(&self.pool).await.is_ok();
        let backlog = match self.redis.get().await {
            Ok(c) => iris_redis::streams::backlog(&c, MAIL_STREAM, STREAM_GROUP)
                .await
                .unwrap_or_default(),
            Err(_) => iris_redis::streams::Backlog::default(),
        };
        iris_api::BufferStatus {
            pending_count: backlog.pending,
            oldest_pending_age_seconds: backlog.oldest_age_secs,
            postgres_reachable,
        }
    }
}

/// The streams Iris reads.
const STREAMS: [&str; 2] = [MAIL_STREAM, DSN_STREAM];
/// Longest wait for the state of the streams.
const STREAMS_TIMEOUT: Duration = Duration::from_secs(3);

/// Valkey-backed config-kick publisher (003 US1). Best-effort: a publish failure
/// is logged and swallowed, since the periodic reconcile is the backstop.
#[derive(Debug)]
pub struct RedisConfigKicker {
    pub redis: RedisHandle,
}

#[async_trait::async_trait]
impl iris_api::ConfigKicker for RedisConfigKicker {
    async fn kick(&self, epoch: i64) {
        let published = match self.redis.get().await {
            Ok(mut conn) => iris_redis::publish_config_kick(&mut conn, epoch)
                .await
                .map_err(|e| DomainError::dependency(e.to_string())),
            Err(e) => Err(e),
        };
        if let Err(e) = published {
            tracing::warn!(epoch, error = %e, "config kick publish failed; peers will reconcile on the next tick");
        }
    }
}
