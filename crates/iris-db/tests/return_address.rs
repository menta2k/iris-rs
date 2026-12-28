//! Spec 026: there is one secret, whoever makes it. Skips without Postgres.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use iris_core::ReturnAddressSecretRepository;
use iris_db::PgReturnAddressSecretRepository;
use iris_testkit::{postgres_available, TestDb};

#[tokio::test]
async fn nodes_that_start_together_get_the_same_secret() {
    if !postgres_available().await {
        return;
    }
    let db = TestDb::new().await;
    let repo = Arc::new(PgReturnAddressSecretRepository::new(db.pool().clone()));
    assert_eq!(repo.get().await.unwrap(), None);
    let nodes: Vec<_> = (0..8)
        .map(|n| {
            let repo = repo.clone();
            tokio::spawn(async move { repo.get_or_insert(&format!("secret-{n}")).await.unwrap() })
        })
        .collect();
    let stored = {
        let mut got = vec![];
        for node in nodes {
            got.push(node.await.unwrap());
        }
        got.dedup();
        assert_eq!(got.len(), 1, "{got:?}");
        got.remove(0)
    };
    assert_eq!(repo.get().await.unwrap(), Some(stored));
}
