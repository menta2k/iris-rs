//! T019 [US1] — injection authenticates without a synchronous Postgres read.
//!
//! Proves the `CachingInjectionRepository` decorator serves `/inject` auth from
//! the Valkey cache so a Postgres outage does not reject injection for known
//! credentials (spec 002-cluster-ha SC-001, research D6). Infra-free: the inner
//! repository and the cache are in-memory fakes; "Postgres down" is the inner
//! repo returning a dependency error.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_api::CachingInjectionRepository;
use iris_core::repo::{
    CachedInjectionAuth, InjectionAuthCache, InjectionAuthMaterial, InjectionRepository,
    NewInjectionCredential,
};
use iris_core::{DomainError, DomainResult, InjectionCredential};
use uuid::Uuid;

/// Inner repository fake. `pg_up = false` simulates Postgres being unreachable:
/// every call errors, exactly as the real repo would when the DB node is down.
struct FakeRepo {
    pg_up: bool,
    material: Option<InjectionAuthMaterial>,
}

#[async_trait]
impl InjectionRepository for FakeRepo {
    async fn list(&self) -> DomainResult<Vec<InjectionCredential>> {
        Err(DomainError::dependency("pg down"))
    }
    async fn create(&self, _new: NewInjectionCredential) -> DomainResult<InjectionCredential> {
        Err(DomainError::dependency("pg down"))
    }
    async fn set_password(&self, _id: Uuid, _enc: &str) -> DomainResult<()> {
        Err(DomainError::dependency("pg down"))
    }
    async fn set_enabled(&self, _id: Uuid, _enabled: bool) -> DomainResult<InjectionCredential> {
        Err(DomainError::dependency("pg down"))
    }
    async fn delete(&self, _id: Uuid) -> DomainResult<()> {
        Err(DomainError::dependency("pg down"))
    }
    async fn auth_material(&self, _username: &str) -> DomainResult<Option<InjectionAuthMaterial>> {
        if self.pg_up {
            Ok(self.material.clone())
        } else {
            Err(DomainError::dependency("pg down"))
        }
    }
}

/// In-memory stand-in for the Valkey auth cache.
#[derive(Default)]
struct FakeCache {
    by_user: Mutex<HashMap<String, CachedInjectionAuth>>,
    id_to_user: Mutex<HashMap<Uuid, String>>,
}

#[async_trait]
impl InjectionAuthCache for FakeCache {
    async fn get_by_username(&self, username: &str) -> DomainResult<Option<CachedInjectionAuth>> {
        Ok(self.by_user.lock().unwrap().get(username).cloned())
    }
    async fn username_for_id(&self, id: Uuid) -> DomainResult<Option<String>> {
        Ok(self.id_to_user.lock().unwrap().get(&id).cloned())
    }
    async fn put(&self, entry: &CachedInjectionAuth) -> DomainResult<()> {
        self.by_user
            .lock()
            .unwrap()
            .insert(entry.username.clone(), entry.clone());
        self.id_to_user
            .lock()
            .unwrap()
            .insert(entry.id, entry.username.clone());
        Ok(())
    }
    async fn invalidate_by_id(&self, id: Uuid) -> DomainResult<()> {
        if let Some(u) = self.id_to_user.lock().unwrap().remove(&id) {
            self.by_user.lock().unwrap().remove(&u);
        }
        Ok(())
    }
}

fn sample_entry(username: &str) -> CachedInjectionAuth {
    CachedInjectionAuth {
        id: Uuid::new_v4(),
        name: "svc".into(),
        username: username.into(),
        enabled: true,
        max_recipients: 1000,
        password_enc: "ENC(secret)".into(),
    }
}

#[tokio::test]
async fn authenticates_from_cache_when_postgres_is_down() {
    let entry = sample_entry("svc");
    let cache = Arc::new(FakeCache::default());
    cache.put(&entry).await.unwrap();

    // Postgres is down — the inner repo errors on every call.
    let repo = CachingInjectionRepository::new(
        Arc::new(FakeRepo {
            pg_up: false,
            material: None,
        }),
        cache,
    );

    let got = repo
        .auth_material("svc")
        .await
        .expect("cache hit must not surface the Postgres error")
        .expect("known credential must authenticate from cache");
    assert_eq!(got.credential.username, "svc");
    assert!(got.credential.enabled);
    assert_eq!(got.password_enc, "ENC(secret)");
}

#[tokio::test]
async fn unknown_credential_during_outage_is_rejected_not_errored_via_cache() {
    // Not cached + Postgres down ⇒ the cold path hits the inner error. This is a
    // genuine failure (we cannot authenticate an unknown credential offline),
    // and it surfaces as an error rather than a false accept.
    let repo = CachingInjectionRepository::new(
        Arc::new(FakeRepo {
            pg_up: false,
            material: None,
        }),
        Arc::new(FakeCache::default()),
    );
    assert!(repo.auth_material("ghost").await.is_err());
}

#[tokio::test]
async fn cold_miss_reads_postgres_then_populates_cache() {
    let id = Uuid::new_v4();
    let material = InjectionAuthMaterial {
        credential: InjectionCredential {
            id,
            name: "svc".into(),
            username: "svc".into(),
            enabled: true,
            max_recipients: 500,
        },
        password_enc: "ENC(fresh)".into(),
    };
    let cache = Arc::new(FakeCache::default());
    let repo = CachingInjectionRepository::new(
        Arc::new(FakeRepo {
            pg_up: true,
            material: Some(material),
        }),
        cache.clone(),
    );

    // First call: cache miss → reads the inner repo.
    let got = repo.auth_material("svc").await.unwrap().unwrap();
    assert_eq!(got.password_enc, "ENC(fresh)");

    // The cache is now warmed, so a later call survives a Postgres outage.
    assert!(cache.get_by_username("svc").await.unwrap().is_some());
    assert_eq!(
        cache.username_for_id(id).await.unwrap().as_deref(),
        Some("svc")
    );
}
