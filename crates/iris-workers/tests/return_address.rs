//! Spec 026: one secret for the cluster, on every node, and never an empty one.

use std::path::Path;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::snapshot::VerpSettings;
use iris_core::{
    encode_verp_return_path, ConfigSnapshot, DomainError, DomainResult,
    ReturnAddressSecretRepository, SecretMaterializer, VerpKey,
};
use iris_secrets::Cipher;
use iris_workers::{ReturnAddressKeys, ReturnAddressMaterializer};

#[derive(Default)]
struct Store {
    secret: Mutex<Option<String>>,
    down: Mutex<bool>,
}

#[async_trait]
impl ReturnAddressSecretRepository for Store {
    async fn get(&self) -> DomainResult<Option<String>> {
        if *self.down.lock().unwrap() {
            return Err(DomainError::dependency("database: down"));
        }
        Ok(self.secret.lock().unwrap().clone())
    }
    async fn get_or_insert(&self, candidate: &str) -> DomainResult<String> {
        let mut secret = self.secret.lock().unwrap();
        Ok(secret.get_or_insert_with(|| candidate.into()).clone())
    }
}

fn cipher() -> Cipher {
    Cipher::from_bytes(&[7; 32]).unwrap()
}

fn snapshot(path: &Path) -> ConfigSnapshot {
    let mut snapshot = ConfigSnapshot::default();
    snapshot.global.verp = VerpSettings {
        enabled: true,
        key_path: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    snapshot
}

fn address(secret: &str) -> String {
    encode_verp_return_path("m-1", secret.as_bytes(), "bounce.test", 16)
}

#[tokio::test]
async fn all_nodes_get_the_same_secret() {
    let store = Arc::new(Store::default());
    let folder = tempfile::tempdir().unwrap();
    let mut written = vec![];
    for node in ["a", "b"] {
        let path = folder.path().join(node).join("k.key");
        ReturnAddressMaterializer::new(store.clone(), cipher())
            .materialize(&snapshot(&path))
            .await
            .unwrap();
        written.push(std::fs::read_to_string(path).unwrap());
    }
    assert_eq!(written[0], written[1]);
    assert_eq!(written[0].len(), 64);
    assert!(written[0].chars().all(|c| c.is_ascii_hexdigit()));
    let stored = store.secret.lock().unwrap().clone().unwrap();
    assert!(!stored.contains(&written[0]), "encrypted");
}

#[tokio::test]
async fn no_secret_is_made_when_the_policy_needs_none() {
    let store = Arc::new(Store::default());
    ReturnAddressMaterializer::new(store.clone(), cipher())
        .materialize(&ConfigSnapshot::default())
        .await
        .unwrap();
    assert!(store.secret.lock().unwrap().is_none());
}

#[tokio::test]
async fn bounces_are_recognised_as_soon_as_there_is_a_secret() {
    let store = Arc::new(Store::default());
    let keys = ReturnAddressKeys::configured(Some(VerpKey::new("from-file", 16)))
        .with_stored(store.clone(), cipher());
    let id = |address: String| {
        let keys = keys.clone();
        async move { keys.message_id(&address).await.unwrap() }
    };
    assert_eq!(id(address("from-file")).await.as_deref(), Some("m-1"));
    assert_eq!(id(address("shared")).await, None);
    assert_eq!(id(address("")).await, None, "an empty secret is none");

    *store.secret.lock().unwrap() = Some(cipher().encrypt(b"shared").unwrap());
    assert_eq!(id(address("shared")).await.as_deref(), Some("m-1"));
    assert_eq!(id(address("from-file")).await.as_deref(), Some("m-1"));
    assert_eq!(id(address("forged")).await, None);

    *store.down.lock().unwrap() = true;
    assert_eq!(id(address("shared")).await.as_deref(), Some("m-1"), "known");
}

/// Otherwise the bounce would be taken as forged, and have no effect.
#[tokio::test]
async fn an_unreadable_secret_is_an_error() {
    let store = Arc::new(Store::default());
    *store.down.lock().unwrap() = true;
    let keys = ReturnAddressKeys::default().with_stored(store, cipher());
    assert!(keys.message_id(&address("shared")).await.is_err());
    assert_eq!(keys.message_id("someone@bounce.test").await.unwrap(), None);
}
