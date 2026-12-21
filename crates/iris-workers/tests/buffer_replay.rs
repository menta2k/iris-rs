//! T024 [US2]: buffered-event replay after a Postgres outage. Proves the
//! ack-gating contract (research D2/D6) on real Valkey consumer-group
//! primitives: a consumer that reads events but cannot persist them (Postgres
//! down) never acks, so the entries stay pending — no loss — and a later
//! consumer reclaims and persists them exactly once on recovery. Requires dev
//! Redis; skips if unreachable (same gate as the other stream tests).

use std::collections::HashSet;

use iris_redis::streams::backlog;
use iris_redis::{connect, Consumer, StreamProducer};
use iris_testkit::{test_redis_url, unique};

async fn redis_or_skip() -> Option<iris_redis::IrisConn> {
    connect(&test_redis_url()).await.ok()
}

#[tokio::test]
async fn buffered_events_replay_exactly_once_after_outage() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let key = unique("iris.test.replay");
    let group = "g";

    // Consumer "a" reads the whole batch. Postgres is down, so it never acks.
    let a = Consumer::connect(conn.clone(), &key, group, "a")
        .await
        .unwrap();
    let producer = StreamProducer::new(conn.clone(), &key);
    for i in 0..5 {
        producer
            .produce(&[("kumo_id", &format!("m-{i}")), ("type", "Delivery")])
            .await
            .unwrap();
    }

    let first = a.read(64, 1000).await.unwrap();
    assert_eq!(first.len(), 5, "consumer reads the batch");
    // No ack (the persist failed) → every entry buffers in the PEL. No loss.
    assert_eq!(
        backlog(&conn, &key, group).await.unwrap().pending,
        5,
        "all 5 events are buffered, not lost"
    );

    // Postgres recovers. A fresh consumer reclaims the abandoned work (min-idle
    // 0 so the just-read entries are immediately eligible) and acks exactly once.
    let b = Consumer::connect(conn.clone(), &key, group, "b")
        .await
        .unwrap();
    let reclaimed = b.reclaim(0, 64).await.unwrap();
    let distinct: HashSet<String> = reclaimed
        .iter()
        .filter_map(|m| m.fields.get("kumo_id").cloned())
        .collect();
    assert_eq!(
        distinct.len(),
        5,
        "each distinct event is reclaimed exactly once"
    );

    let ids: Vec<String> = reclaimed.iter().map(|m| m.id.clone()).collect();
    b.ack(&ids).await.unwrap();
    assert_eq!(
        backlog(&conn, &key, group).await.unwrap().pending,
        0,
        "the backlog drains to zero once the replayed events are persisted"
    );
}

#[tokio::test]
async fn poison_entry_is_dead_lettered_not_dropped() {
    // T028 (FR-007): an unparseable "poison" entry is preserved on the
    // dead-letter stream (with its reason + source id) and acked off the live
    // stream, so it neither wedges the backlog nor vanishes silently.
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let key = unique("iris.test.poison");
    let group = "g";
    let c = Consumer::connect(conn.clone(), &key, group, "c")
        .await
        .unwrap();
    StreamProducer::new(conn.clone(), &key)
        .produce(&[("result", "{not json")])
        .await
        .unwrap();

    let batch = c.read(10, 1000).await.unwrap();
    assert_eq!(batch.len(), 1);

    // Attach a DLQ reader (group at `$`) BEFORE dead-lettering, so its `>` read
    // sees the entry the dead_letter XADD appends.
    let dlq = Consumer::connect(conn.clone(), &format!("{key}.deadletter"), "dlqg", "dc")
        .await
        .unwrap();

    c.dead_letter(&batch[0], "bad json: test").await.unwrap();
    let ids: Vec<String> = batch.iter().map(|m| m.id.clone()).collect();
    c.ack(&ids).await.unwrap();

    assert_eq!(
        backlog(&conn, &key, group).await.unwrap().pending,
        0,
        "poison entry is acked off the live stream"
    );

    let preserved = dlq.read(10, 1000).await.unwrap();
    assert_eq!(preserved.len(), 1, "poison entry preserved on the DLQ");
    assert_eq!(
        preserved[0].fields.get("result").map(String::as_str),
        Some("{not json"),
        "original payload is preserved"
    );
    assert_eq!(
        preserved[0].fields.get("_dead_reason").map(String::as_str),
        Some("bad json: test")
    );
}
