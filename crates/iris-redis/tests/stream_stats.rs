//! Spec 009 US4 (FR-015) — how much is waiting on a stream. Skips without Redis.

use iris_redis::streams::{stats, StreamStats};
use iris_redis::{connect, Consumer};
use iris_testkit::{test_redis_url, unique};

#[tokio::test]
async fn waiting_unacknowledged_and_oldest_are_told_apart() {
    let Ok(mut conn) = connect(&test_redis_url()).await else {
        eprintln!("skipping: Redis not reachable");
        return;
    };
    let key = unique("iris.test.stats");
    let empty = stats(&conn, &key, "g").await.unwrap();
    let nothing = StreamStats {
        waiting: Some(0),
        ..Default::default()
    };
    assert_eq!(empty, nothing, "the stream does not exist");

    let now_ms = chrono::Utc::now().timestamp_millis();
    for age_secs in [100_i64, 50, 10] {
        let id = format!("{}-0", now_ms - age_secs * 1_000);
        let _: String = redis::cmd("XADD")
            .arg(&[&key, &id, "k", "v"])
            .query_async(&mut conn)
            .await
            .unwrap();
    }
    let near = |age: Option<u64>, want: u64| age.is_some_and(|a| (want..want + 5).contains(&a));

    let s = stats(&conn, &key, "g").await.unwrap();
    assert_eq!((s.waiting, s.unacknowledged), (Some(3), 0), "no group yet");
    assert!(near(s.oldest_age_secs, 100), "{s:?}");

    let consumer = Consumer::connect(conn.clone(), &key, "g", "c")
        .await
        .unwrap();
    let first = consumer.read(1, 10).await.unwrap();
    let s = stats(&conn, &key, "g").await.unwrap();
    assert_eq!((s.waiting, s.unacknowledged), (Some(2), 1));
    assert!(near(s.oldest_age_secs, 100), "{s:?}");

    consumer.ack(&[first[0].id.clone()]).await.unwrap();
    consumer.dead_letter(&first[0], "bad").await.unwrap();
    let s = stats(&conn, &key, "g").await.unwrap();
    assert_eq!((s.waiting, s.unacknowledged), (Some(2), 0));
    assert_eq!(s.dead_lettered, 1);
    assert!(near(s.oldest_age_secs, 50), "of those not read yet: {s:?}");

    let rest = consumer.read(10, 10).await.unwrap();
    let ids: Vec<String> = rest.into_iter().map(|m| m.id).collect();
    consumer.ack(&ids).await.unwrap();
    let s = stats(&conn, &key, "g").await.unwrap();
    assert_eq!((s.waiting, s.oldest_age_secs), (Some(0), None));
}
