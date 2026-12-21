//! Caching decorators over repositories (spec 002-cluster-ha US1 / D6).
//!
//! [`CachingInjectionRepository`] wraps an [`InjectionRepository`] with a
//! Valkey-backed [`InjectionAuthCache`] so the `/inject` hot path authenticates
//! from the cache first — known credentials keep authenticating even while
//! Postgres is unreachable. Mutations write through to the inner repository and
//! then refresh the cache; cache errors are non-fatal (best-effort), so caching
//! never makes a request fail that would otherwise succeed.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::repo::{
    CachedInjectionAuth, InjectionAuthCache, InjectionAuthMaterial, InjectionRepository,
    NewInjectionCredential,
};
use iris_core::{DomainResult, InjectionCredential};
use uuid::Uuid;

/// Write-through caching decorator over an [`InjectionRepository`].
pub struct CachingInjectionRepository {
    inner: Arc<dyn InjectionRepository>,
    cache: Arc<dyn InjectionAuthCache>,
}

impl std::fmt::Debug for CachingInjectionRepository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachingInjectionRepository")
            .finish_non_exhaustive()
    }
}

impl CachingInjectionRepository {
    #[must_use]
    pub fn new(inner: Arc<dyn InjectionRepository>, cache: Arc<dyn InjectionAuthCache>) -> Self {
        Self { inner, cache }
    }

    /// Log a best-effort cache mutation that failed, so a missed invalidation
    /// (which could otherwise let a stale entry keep authenticating until its
    /// TTL) is at least visible (security review MEDIUM-3).
    fn log_cache_err(op: &str, res: DomainResult<()>) {
        if let Err(e) = res {
            tracing::warn!(target: "iris::injauth", op, error = %e, "injection-auth cache update failed");
        }
    }

    fn entry_of(c: &InjectionCredential, password_enc: String) -> CachedInjectionAuth {
        CachedInjectionAuth {
            id: c.id,
            name: c.name.clone(),
            username: c.username.clone(),
            enabled: c.enabled,
            max_recipients: c.max_recipients,
            password_enc,
        }
    }
}

#[async_trait]
impl InjectionRepository for CachingInjectionRepository {
    async fn list(&self) -> DomainResult<Vec<InjectionCredential>> {
        self.inner.list().await
    }

    async fn create(&self, new: NewInjectionCredential) -> DomainResult<InjectionCredential> {
        let password_enc = new.password_enc.clone();
        let c = self.inner.create(new).await?;
        Self::log_cache_err(
            "create",
            self.cache.put(&Self::entry_of(&c, password_enc)).await,
        );
        Ok(c)
    }

    async fn set_password(&self, id: Uuid, password_enc: &str) -> DomainResult<()> {
        self.inner.set_password(id, password_enc).await?;
        // Invalidate rather than mutate in place: the next auth cold-reads the
        // new ciphertext from Postgres and re-populates. This fails safe — a
        // dropped entry falls back to the source of truth, a stale one would not.
        Self::log_cache_err("set_password", self.cache.invalidate_by_id(id).await);
        Ok(())
    }

    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<InjectionCredential> {
        let c = self.inner.set_enabled(id, enabled).await?;
        // Invalidate so a disable can never be defeated by a stale `enabled=true`
        // cache entry; the next auth reads the authoritative row from Postgres.
        Self::log_cache_err("set_enabled", self.cache.invalidate_by_id(id).await);
        Ok(c)
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        self.inner.delete(id).await?;
        Self::log_cache_err("delete", self.cache.invalidate_by_id(id).await);
        Ok(())
    }

    async fn auth_material(&self, username: &str) -> DomainResult<Option<InjectionAuthMaterial>> {
        // Cache first: authentication survives a Postgres outage for known
        // credentials (US1). A cache error falls through to the inner repo.
        if let Ok(Some(e)) = self.cache.get_by_username(username).await {
            return Ok(Some(InjectionAuthMaterial {
                credential: InjectionCredential {
                    id: e.id,
                    name: e.name,
                    username: e.username,
                    enabled: e.enabled,
                    max_recipients: e.max_recipients,
                },
                password_enc: e.password_enc,
            }));
        }
        // Cold path: read Postgres, then populate the cache for next time.
        let material = self.inner.auth_material(username).await?;
        if let Some(m) = &material {
            Self::log_cache_err(
                "populate",
                self.cache
                    .put(&Self::entry_of(&m.credential, m.password_enc.clone()))
                    .await,
            );
        }
        Ok(material)
    }
}
