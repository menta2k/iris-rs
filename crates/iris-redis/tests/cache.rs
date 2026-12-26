//! SuppressionCache + Cache round-trips. Requires dev Redis; skips if
//! unreachable (same gate as the streams test).

use std::time::Duration;

use iris_redis::cache::{ActiveSuppression, SuppressionKeys};
use iris_redis::{connect, Cache, SuppressionCache};
use iris_testkit::{test_redis_url, unique};

async fn redis_or_skip() -> Option<iris_redis::IrisConn> {
    connect(&test_redis_url()).await.ok()
}

#[tokio::test]
async fn suppression_cache_writes_reads_and_scans() {
    let Some(conn) = redis_or_skip().await else {
        eprintln!("skipping: Redis not reachable");
        return;
    };
    let cache = SuppressionCache::with_namespace(conn, unique("ns:"));
    let block = SuppressionKeys {
        addresses: vec!["A@Example.com".into(), "a@example.com".into()],
        active: Some(ActiveSuppression {
            reason: "hard-bounce".into(),
            ttl_secs: Some(60),
        }),
    };
    cache.apply(std::slice::from_ref(&block)).await.unwrap();
    assert!(cache.is_suppressed("A@Example.com").await.unwrap());
    assert!(cache.is_suppressed("a@example.com").await.unwrap());

    let mut found = Vec::new();
    for node in cache.nodes().await.unwrap() {
        let mut cursor = 0;
        loop {
            let page = cache.scan(&node, cursor).await.unwrap();
            found.extend(page.entries);
            cursor = page.next;
            if cursor == 0 {
                break;
            }
        }
    }
    found.sort_by(|a, b| a.address.cmp(&b.address));
    assert_eq!(found.len(), 2, "only this namespace");
    assert_eq!(found[0].address, "A@Example.com");
    assert_eq!(found[0].reason, "hard-bounce");
    assert!(matches!(found[0].ttl_secs, Some(1..=60)));

    cache
        .apply(&[SuppressionKeys {
            active: None,
            ..block
        }])
        .await
        .unwrap();
    assert!(!cache.is_suppressed("a@example.com").await.unwrap());

    assert!(!cache.is_seeded().await.unwrap());
    cache.mark_seeded().await.unwrap();
    assert!(cache.is_seeded().await.unwrap());
}

#[tokio::test]
async fn generic_cache_get_set_exists_del_with_ttl() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let cache = Cache::new(conn, unique("test-cache"));
    let key = "k1";

    assert_eq!(cache.get(key).await.unwrap(), None);
    assert!(!cache.exists(key).await.unwrap());

    cache
        .set(key, "v1", Some(Duration::from_secs(30)))
        .await
        .unwrap();
    assert_eq!(cache.get(key).await.unwrap().as_deref(), Some("v1"));
    assert!(cache.exists(key).await.unwrap());

    cache.del(key).await.unwrap();
    assert_eq!(cache.get(key).await.unwrap(), None);
}
