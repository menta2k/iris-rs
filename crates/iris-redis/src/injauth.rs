//! Valkey-backed injection auth cache (spec 002-cluster-ha US1 / D6). Stores,
//! per credential, the AES-GCM-encrypted material the `/inject` endpoint needs
//! to authenticate — so a Postgres outage does not stop mail injection for
//! known credentials. Two keys per credential: `u:<username>` → the JSON entry,
//! and `i:<id>` → the username (so id-only mutations can refresh/invalidate).
//! No plaintext secret is ever stored (`password_enc` is the ciphertext).

use async_trait::async_trait;
use iris_core::repo::{CachedInjectionAuth, InjectionAuthCache};
use iris_core::DomainError;
use uuid::Uuid;

use crate::cache::Cache;
use crate::conn::IrisConn;

/// Redis/Valkey implementation of [`InjectionAuthCache`].
#[derive(Clone, Debug)]
pub struct RedisInjectionAuthCache {
    cache: Cache,
}

impl RedisInjectionAuthCache {
    #[must_use]
    pub fn new(conn: IrisConn) -> Self {
        Self {
            cache: Cache::new(conn, "injauth"),
        }
    }
}

#[async_trait]
impl InjectionAuthCache for RedisInjectionAuthCache {
    async fn get_by_username(
        &self,
        username: &str,
    ) -> Result<Option<CachedInjectionAuth>, DomainError> {
        match self.cache.get(&format!("u:{username}")).await? {
            Some(s) => serde_json::from_str(&s)
                .map(Some)
                .map_err(|e| DomainError::dependency(format!("injauth decode: {e}"))),
            None => Ok(None),
        }
    }

    async fn username_for_id(&self, id: Uuid) -> Result<Option<String>, DomainError> {
        self.cache.get(&format!("i:{id}")).await
    }

    async fn put(&self, entry: &CachedInjectionAuth) -> Result<(), DomainError> {
        let json = serde_json::to_string(entry)
            .map_err(|e| DomainError::dependency(format!("injauth encode: {e}")))?;
        // No TTL: the entry must outlast a Postgres outage; invalidation is explicit.
        self.cache
            .set(&format!("u:{}", entry.username), &json, None)
            .await?;
        self.cache
            .set(&format!("i:{}", entry.id), &entry.username, None)
            .await?;
        Ok(())
    }

    async fn invalidate_by_id(&self, id: Uuid) -> Result<(), DomainError> {
        if let Some(username) = self.cache.get(&format!("i:{id}")).await? {
            self.cache.del(&format!("u:{username}")).await?;
        }
        self.cache.del(&format!("i:{id}")).await?;
        Ok(())
    }
}
