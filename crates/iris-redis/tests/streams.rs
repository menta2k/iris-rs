//! T021 — stream round-trip with redelivery: read → (crash, no ack) → reclaim
//! re-delivers; ack removes from pending. Plus a cache TTL round-trip.
//! Requires dev Redis (docker compose up); skips if unreachable.

use iris_redis::{connect, Cache, Consumer, StreamProducer};
use iris_testkit::{test_redis_url, unique};
use std::time::Duration;

async fn redis_or_skip() -> Option<iris_redis::IrisConn> {
    connect(&test_redis_url()).await.ok()
}

#[tokio::test]
async fn stream_roundtrip_with_redelivery() {
    let Some(conn) = redis_or_skip().await else {
        eprintln!("skipping: Redis not reachable (run docker compose up)");
        return;
    };
    let key = unique("iris.test.stream");
    let group = "g1";

    let consumer_a = Consumer::connect(conn.clone(), &key, group, "a")
        .await
        .unwrap();
    let producer = StreamProducer::new(conn.clone(), &key);
    producer
        .produce(&[("kumo_id", "m-1"), ("type", "delivery")])
        .await
        .unwrap();

    // Consumer A reads but does NOT ack (simulating a crash).
    let batch = consumer_a.read(10, 100).await.unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch[0].fields.get("kumo_id").map(String::as_str),
        Some("m-1")
    );

    // A second consumer reclaims the unacked entry (min idle 0 for the test).
    let consumer_b = Consumer::connect(conn.clone(), &key, group, "b")
        .await
        .unwrap();
    let reclaimed = consumer_b.reclaim(0, 10).await.unwrap();
    assert_eq!(reclaimed.len(), 1, "unacked entry must be reclaimable");
    assert_eq!(
        reclaimed[0].id, batch[0].id,
        "same entry, no duplication of payload"
    );

    // Ack it; a further reclaim yields nothing (no double-processing).
    consumer_b.ack(&[reclaimed[0].id.clone()]).await.unwrap();
    let after_ack = consumer_b.reclaim(0, 10).await.unwrap();
    assert!(after_ack.is_empty(), "acked entry must not be redelivered");
}

#[tokio::test]
async fn cache_ttl_roundtrip() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let cache = Cache::new(conn, unique("iris.test.cache"));
    let key = "user@example.com";

    assert!(!cache.exists(key).await.unwrap());
    cache
        .set(key, "hard-bounce", Some(Duration::from_secs(60)))
        .await
        .unwrap();
    assert!(cache.exists(key).await.unwrap());
    assert_eq!(
        cache.get(key).await.unwrap().as_deref(),
        Some("hard-bounce")
    );
    cache.del(key).await.unwrap();
    assert!(!cache.exists(key).await.unwrap());
}

/// Spec 009 FR-009: events written before Iris first connected are not lost.
#[tokio::test]
async fn a_new_group_reads_earlier_events_and_an_existing_one_keeps_its_place() {
    let Some(conn) = redis_or_skip().await else {
        eprintln!("skipping: Redis not reachable");
        return;
    };
    let key = unique("iris.test.first");
    let producer = StreamProducer::new(conn.clone(), &key);
    producer.produce(&[("n", "1")]).await.unwrap();

    let first = Consumer::connect(conn.clone(), &key, "g", "a")
        .await
        .unwrap();
    let batch = first.read(10, 100).await.unwrap();
    assert_eq!(batch.len(), 1, "the event from before the group existed");
    first.ack(&[batch[0].id.clone()]).await.unwrap();

    producer.produce(&[("n", "2")]).await.unwrap();
    let again = Consumer::connect(conn, &key, "g", "a").await.unwrap();
    let batch = again.read(10, 100).await.unwrap();
    assert_eq!(batch.len(), 1, "only what is new");
    assert_eq!(batch[0].fields["n"], "2");
}
