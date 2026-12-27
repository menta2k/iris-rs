//! A small key/value cache, and the suppression lookup the generated policy
//! consults at SMTP time.

use std::time::Duration;

use iris_core::DomainError;
use redis::AsyncCommands;

use crate::handle::RedisHandle;
use crate::scan::{self, ScanNode};

fn map_err(e: redis::RedisError) -> DomainError {
    DomainError::dependency(format!("redis cache: {e}"))
}

/// A namespaced key/value cache with TTLs.
#[derive(Clone)]
pub struct Cache {
    redis: RedisHandle,
    prefix: String,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cache")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl Cache {
    #[must_use]
    pub fn new(redis: impl Into<RedisHandle>, prefix: impl Into<String>) -> Self {
        Self {
            redis: redis.into(),
            prefix: prefix.into(),
        }
    }

    fn k(&self, key: &str) -> String {
        format!("{}:{}", self.prefix, key)
    }

    /// Set `key` to `value` with a time-to-live. A zero/none TTL means no expiry.
    ///
    /// # Errors
    /// Dependency error if the SET fails.
    pub async fn set(
        &self,
        key: &str,
        value: &str,
        ttl: Option<Duration>,
    ) -> Result<(), DomainError> {
        let mut conn = self.redis.get().await?;
        let k = self.k(key);
        match ttl {
            Some(ttl) if ttl.as_secs() > 0 => conn
                .set_ex::<_, _, ()>(k, value, ttl.as_secs())
                .await
                .map_err(map_err),
            _ => conn.set::<_, _, ()>(k, value).await.map_err(map_err),
        }
    }

    /// Get `key`, or `None` if absent/expired.
    ///
    /// # Errors
    /// Dependency error if the GET fails.
    pub async fn get(&self, key: &str) -> Result<Option<String>, DomainError> {
        let mut conn = self.redis.get().await?;
        conn.get(self.k(key)).await.map_err(map_err)
    }

    /// Whether `key` is present (and unexpired).
    ///
    /// # Errors
    /// Dependency error if the EXISTS fails.
    pub async fn exists(&self, key: &str) -> Result<bool, DomainError> {
        let mut conn = self.redis.get().await?;
        conn.exists(self.k(key)).await.map_err(map_err)
    }

    /// Remove `key`.
    ///
    /// # Errors
    /// Dependency error if the DEL fails.
    pub async fn del(&self, key: &str) -> Result<(), DomainError> {
        let mut conn = self.redis.get().await?;
        conn.del::<_, ()>(self.k(key)).await.map_err(map_err)
    }
}

/// The "filled" flag expires, so the lookup is rewritten in full this often.
/// That repairs losses the flag cannot show, such as one cluster node losing its
/// data while the node holding the flag did not.
const SEEDED_TTL_SECS: u64 = 3_600;

/// `PTTL` of a key that does not exist; -1 means it never expires.
const KEY_GONE: i64 = -2;

/// How long one batch of suppression changes may take.
const APPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// An active suppression as the lookup needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSuppression {
    pub reason: String,
    /// `None` never expires.
    pub ttl_secs: Option<u64>,
}

/// The wanted state of one suppressed (or no longer suppressed) address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuppressionKeys {
    /// Every spelling to write: the SMTP-time lookup is case-sensitive.
    pub addresses: Vec<String>,
    /// `None` removes the keys.
    pub active: Option<ActiveSuppression>,
}

/// A suppression found in Redis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedSuppression {
    pub address: String,
    pub reason: String,
    pub ttl_secs: Option<u64>,
}

/// One page of a scan; `next == 0` means the node is finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanPage {
    pub next: u64,
    pub entries: Vec<ScannedSuppression>,
}

/// The fast suppression lookup: a `suppress:<address>` key per address with its
/// remaining lifetime, read by the generated policy at SMTP time (spec FR-029).
/// It is a copy; the durable list is in the database.
#[derive(Clone, Debug)]
pub struct SuppressionCache {
    redis: RedisHandle,
    namespace: String,
}

impl SuppressionCache {
    #[must_use]
    pub fn new(redis: impl Into<RedisHandle>) -> Self {
        Self::with_namespace(redis, "")
    }

    /// Prefix every key with `namespace`. The generated policy reads the empty
    /// namespace; others are for tests that share a server.
    #[must_use]
    pub fn with_namespace(redis: impl Into<RedisHandle>, namespace: impl Into<String>) -> Self {
        Self {
            redis: redis.into(),
            namespace: namespace.into(),
        }
    }

    fn prefix(&self) -> String {
        format!("{}suppress:", self.namespace)
    }

    fn key(&self, address: &str) -> String {
        format!("{}suppress:{address}", self.namespace)
    }

    fn seeded_key(&self) -> String {
        format!("{}iris:suppression:seeded", self.namespace)
    }

    /// Write or remove the given addresses. Repeating it is harmless.
    ///
    /// # Errors
    /// Dependency error if any change failed or the batch took too long.
    pub async fn apply(&self, changes: &[SuppressionKeys]) -> Result<(), DomainError> {
        let conn = self.redis.get().await?;
        // One command per key, sent together: in a cluster the keys live on
        // different nodes, so they cannot share a pipeline.
        let commands = changes.iter().flat_map(|change| {
            let conn = &conn;
            change.addresses.iter().map(move |address| {
                let mut conn = conn.clone();
                let key = self.key(address);
                async move {
                    match &change.active {
                        Some(ActiveSuppression {
                            reason,
                            ttl_secs: Some(ttl),
                        }) => conn.set_ex::<_, _, ()>(key, reason, (*ttl).max(1)).await,
                        Some(ActiveSuppression { reason, .. }) => {
                            conn.set::<_, _, ()>(key, reason).await
                        }
                        None => conn.del::<_, ()>(key).await,
                    }
                }
            })
        });
        tokio::time::timeout(APPLY_TIMEOUT, futures::future::try_join_all(commands))
            .await
            .map_err(|_| DomainError::dependency("redis cache: suppression update timed out"))?
            .map_err(map_err)?;
        Ok(())
    }

    /// Whether an address is currently suppressed (unexpired key present).
    ///
    /// # Errors
    /// Dependency error if the lookup fails.
    pub async fn is_suppressed(&self, address: &str) -> Result<bool, DomainError> {
        let mut conn = self.redis.get().await?;
        conn.exists(self.key(address)).await.map_err(map_err)
    }

    /// Whether this Redis was filled from the durable list recently. False after
    /// Redis lost its data.
    ///
    /// # Errors
    /// Dependency error if the lookup fails.
    pub async fn is_seeded(&self) -> Result<bool, DomainError> {
        let mut conn = self.redis.get().await?;
        conn.exists(self.seeded_key()).await.map_err(map_err)
    }

    /// Record that this Redis now holds the whole list.
    ///
    /// # Errors
    /// Dependency error if the write fails.
    pub async fn mark_seeded(&self) -> Result<(), DomainError> {
        let mut conn = self.redis.get().await?;
        conn.set_ex(self.seeded_key(), "1", SEEDED_TTL_SECS)
            .await
            .map_err(map_err)
    }

    /// The nodes to [`scan`](Self::scan): every primary of a cluster.
    ///
    /// # Errors
    /// Dependency error if the topology cannot be read.
    pub async fn nodes(&self) -> Result<Vec<ScanNode>, DomainError> {
        scan::nodes(&self.redis.get().await?).await
    }

    /// Read one page of suppressions from one node, starting at cursor 0.
    ///
    /// # Errors
    /// Dependency error if the node cannot be read.
    pub async fn scan(&self, node: &ScanNode, cursor: u64) -> Result<ScanPage, DomainError> {
        let conn = self.redis.get().await?;
        let prefix = self.prefix();
        let (next, keys) = scan::page(&conn, node, cursor, &format!("{prefix}*")).await?;
        let reads = keys.into_iter().map(|key| {
            let (mut a, mut b) = (conn.clone(), conn.clone());
            async move {
                let (reason, ttl_ms) = tokio::try_join!(
                    a.get::<_, Option<Vec<u8>>>(key.clone()),
                    b.pttl::<_, i64>(key.clone())
                )?;
                Ok::<_, redis::RedisError>((key, reason, ttl_ms))
            }
        });
        let found = futures::future::try_join_all(reads)
            .await
            .map_err(map_err)?;
        let entries = found
            .into_iter()
            .filter_map(|(key, reason, ttl_ms)| {
                // A key that expired since the scan has no value any more.
                if ttl_ms == KEY_GONE {
                    return None;
                }
                let reason = String::from_utf8_lossy(&reason?).replace('\0', "");
                Some(ScannedSuppression {
                    address: key.strip_prefix(&prefix)?.to_string(),
                    reason,
                    ttl_secs: u64::try_from(ttl_ms).ok().map(|ms| ms.div_ceil(1000)),
                })
            })
            .collect();
        Ok(ScanPage { next, entries })
    }
}
