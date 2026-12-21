//! T025 [US2] — the event-buffer backlog metric: `streams::pending_count`
//! reflects the consumer-group PEL depth (unacked entries) and drops to zero
//! once entries are acked. Requires dev Redis; skips if unreachable.

use iris_redis::streams::{backlog, pending_count};
use iris_redis::{connect, Consumer, StreamProducer};
use iris_testkit::{test_redis_url, unique};

async fn redis_or_skip() -> Option<iris_redis::IrisConn> {
    connect(&test_redis_url()).await.ok()
}

#[tokio::test]
async fn pending_count_tracks_unacked_then_drains() {
    let Some(conn) = redis_or_skip().await else {
        eprintln!("skipping: Redis not reachable");
        return;
    };
    let key = unique("iris.test.backlog");
    let group = "g1";

    // An unknown group reports zero (NOGROUP is treated as "nothing pending").
    assert_eq!(pending_count(&conn, &key, group).await.unwrap(), 0);

    let consumer = Consumer::connect(conn.clone(), &key, group, "c")
        .await
        .unwrap();
    let producer = StreamProducer::new(conn.clone(), &key);
    for i in 0..5 {
        producer
            .produce(&[("kumo_id", &format!("m-{i}")), ("type", "Delivery")])
            .await
            .unwrap();
    }

    // Read (but do not ack) → entries sit in the pending-entries list.
    let msgs = consumer.read(10, 1000).await.unwrap();
    assert_eq!(msgs.len(), 5);
    assert_eq!(
        pending_count(&conn, &key, group).await.unwrap(),
        5,
        "5 unacked ⇒ backlog 5"
    );
    // backlog() also reports the oldest-pending age (T028).
    let b = backlog(&conn, &key, group).await.unwrap();
    assert_eq!(b.pending, 5);
    assert!(
        b.oldest_age_secs.is_some(),
        "a non-empty backlog has an oldest-entry age"
    );

    // Ack them → backlog drains to zero.
    let ids: Vec<String> = msgs.iter().map(|m| m.id.clone()).collect();
    consumer.ack(&ids).await.unwrap();
    assert_eq!(
        pending_count(&conn, &key, group).await.unwrap(),
        0,
        "all acked ⇒ backlog 0"
    );
}
