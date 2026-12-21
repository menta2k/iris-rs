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
        let _ = self.cache.put(&Self::entry_of(&c, password_enc)).await;
        Ok(c)
    }

    async fn set_password(&self, id: Uuid, password_enc: &str) -> DomainResult<()> {
        self.inner.set_password(id, password_enc).await?;
        // Refresh the cached ciphertext in place (we only have the id here).
        if let Ok(Some(username)) = self.cache.username_for_id(id).await {
            if let Ok(Some(mut entry)) = self.cache.get_by_username(&username).await {
                entry.password_enc = password_enc.to_string();
                let _ = self.cache.put(&entry).await;
            }
        }
        Ok(())
    }

    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<InjectionCredential> {
        let c = self.inner.set_enabled(id, enabled).await?;
        if let Ok(Some(mut entry)) = self.cache.get_by_username(&c.username).await {
            entry.enabled = c.enabled;
            let _ = self.cache.put(&entry).await;
        }
        Ok(c)
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        self.inner.delete(id).await?;
        let _ = self.cache.invalidate_by_id(id).await;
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
            let _ = self
                .cache
                .put(&Self::entry_of(&m.credential, m.password_enc.clone()))
                .await;
        }
        Ok(material)
    }
}
