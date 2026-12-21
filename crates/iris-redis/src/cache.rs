//! The write-through suppression cache: a Redis key per suppressed address with
//! a per-entry TTL, consulted at SMTP time; the database is the durable mirror
//! (spec FR-029). Generic enough to also back other short-lived caches.

use std::time::Duration;

use iris_core::DomainError;
use redis::AsyncCommands;

use crate::conn::IrisConn;

fn map_err(e: redis::RedisError) -> DomainError {
    DomainError::dependency(format!("redis cache: {e}"))
}

/// A namespaced key/value cache with TTLs.
#[derive(Clone)]
pub struct Cache {
    conn: IrisConn,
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
    pub fn new(conn: IrisConn, prefix: impl Into<String>) -> Self {
        Self {
            conn,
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
        let mut conn = self.conn.clone();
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
        let mut conn = self.conn.clone();
        conn.get(self.k(key)).await.map_err(map_err)
    }

    /// Whether `key` is present (and unexpired).
    ///
    /// # Errors
    /// Dependency error if the EXISTS fails.
    pub async fn exists(&self, key: &str) -> Result<bool, DomainError> {
        let mut conn = self.conn.clone();
        conn.exists(self.k(key)).await.map_err(map_err)
    }

    /// Remove `key`.
    ///
    /// # Errors
    /// Dependency error if the DEL fails.
    pub async fn del(&self, key: &str) -> Result<(), DomainError> {
        let mut conn = self.conn.clone();
        conn.del::<_, ()>(self.k(key)).await.map_err(map_err)
    }
}

/// A [`Suppressor`](iris_core::Suppressor) backed by the write-through cache:
/// a key per suppressed address with a per-entry TTL, consulted at SMTP time
/// (spec FR-029). The durable DB mirror is layered on in US4.
#[derive(Clone, Debug)]
pub struct SuppressionCache {
    cache: Cache,
}

impl SuppressionCache {
    #[must_use]
    pub fn new(conn: IrisConn) -> Self {
        Self {
            cache: Cache::new(conn, "suppress"),
        }
    }

    /// Write a suppression key with an optional TTL.
    ///
    /// # Errors
    /// Dependency error if the write fails.
    pub async fn set_suppressed(
        &self,
        address: &str,
        reason: &str,
        ttl_secs: Option<u64>,
    ) -> Result<(), DomainError> {
        self.cache
            .set(address, reason, ttl_secs.map(Duration::from_secs))
            .await
    }

    /// Whether an address is currently suppressed (unexpired key present).
    ///
    /// # Errors
    /// Dependency error if the lookup fails.
    pub async fn is_suppressed(&self, address: &str) -> Result<bool, DomainError> {
        self.cache.exists(address).await
    }

    /// Remove a suppression key.
    ///
    /// # Errors
    /// Dependency error if the delete fails.
    pub async fn remove(&self, address: &str) -> Result<(), DomainError> {
        self.cache.del(address).await
    }
}

#[async_trait::async_trait]
impl iris_core::Suppressor for SuppressionCache {
    async fn suppress(
        &self,
        address: &str,
        reason: &str,
        ttl_secs: Option<u64>,
    ) -> Result<(), DomainError> {
        self.cache
            .set(address, reason, ttl_secs.map(Duration::from_secs))
            .await
    }
}
