//! Used keys (spec 035). Requires dev Redis; skips if unreachable.

use std::sync::Arc;

use iris_core::idempotence::{Claim, IdempotenceStore, Settlement, Ticket};
use iris_redis::{connect, RedisIdempotenceStore};
use iris_testkit::test_redis_url;
use redis::AsyncCommands;
use uuid::Uuid;

async fn store() -> Option<(RedisIdempotenceStore, iris_redis::IrisConn)> {
    let Ok(conn) = connect(&test_redis_url()).await else {
        eprintln!("skipping: Redis not reachable");
        return None;
    };
    Some((RedisIdempotenceStore::new(conn.clone()), conn))
}

fn granted(claim: Claim) -> Ticket {
    match claim {
        Claim::Granted(ticket) => ticket,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_key_counts_once() {
    let Some((store, mut conn)) = store().await else {
        return;
    };
    let who = Uuid::new_v4();
    let ticket = granted(store.claim(who, "order-1").await.unwrap());
    let left: i64 = conn.ttl(&ticket.entry).await.unwrap();
    assert!((100..=120).contains(&left), "{left}");
    assert_eq!(store.claim(who, "order-1").await.unwrap(), Claim::Busy);
    granted(store.claim(who, "order-2").await.unwrap());
    granted(store.claim(Uuid::new_v4(), "order-1").await.unwrap());

    store.settle(&ticket, Settlement::Done).await.unwrap();
    assert_eq!(store.claim(who, "order-1").await.unwrap(), Claim::Done);
    let left: i64 = conn.ttl(&ticket.entry).await.unwrap();
    assert!((14_000..=14_400).contains(&left), "{left}");
    assert!(!ticket.entry.contains("order"), "the key is not stored");
}

#[tokio::test]
async fn the_outcome_decides_whether_a_key_is_free() {
    let Some((store, mut conn)) = store().await else {
        return;
    };
    let who = Uuid::new_v4();
    let first = granted(store.claim(who, "k").await.unwrap());
    store.settle(&first, Settlement::Free).await.unwrap();
    let second = granted(store.claim(who, "k").await.unwrap());
    // Somebody who lost the key changes nothing.
    store.settle(&first, Settlement::Done).await.unwrap();
    assert_eq!(store.claim(who, "k").await.unwrap(), Claim::Busy);
    store.settle(&second, Settlement::Unknown).await.unwrap();
    assert_eq!(store.claim(who, "k").await.unwrap(), Claim::Busy);
    let left: i64 = conn.ttl(&second.entry).await.unwrap();
    assert!(left > 14_000);

    // An entry that expired during the handover is written again.
    let late = granted(store.claim(who, "late").await.unwrap());
    let _: () = conn.del(&late.entry).await.unwrap();
    store.settle(&late, Settlement::Done).await.unwrap();
    assert_eq!(store.claim(who, "late").await.unwrap(), Claim::Done);
}

#[tokio::test]
async fn only_one_of_many_gets_it() {
    let Some((store, _)) = store().await else {
        return;
    };
    let (store, who) = (Arc::new(store), Uuid::new_v4());
    let claims = (0..100).map(|_| {
        let store = store.clone();
        tokio::spawn(async move { store.claim(who, "same").await.unwrap() })
    });
    let claims = futures::future::join_all(claims).await;
    let won = claims
        .iter()
        .filter(|c| matches!(c, Ok(Claim::Granted(_))))
        .count();
    assert_eq!(won, 1);
}
