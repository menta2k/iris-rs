//! SuppressionCache + Cache round-trips. Requires dev Redis; skips if
//! unreachable (same gate as the streams test).

use std::time::Duration;

use iris_core::Suppressor;
use iris_redis::{connect, Cache, SuppressionCache};
use iris_testkit::{test_redis_url, unique};

async fn redis_or_skip() -> Option<iris_redis::IrisConn> {
    connect(&test_redis_url()).await.ok()
}

#[tokio::test]
async fn suppression_cache_set_check_remove() {
    let Some(conn) = redis_or_skip().await else {
        eprintln!("skipping: Redis not reachable");
        return;
    };
    let cache = SuppressionCache::new(conn);
    let addr = unique("user") + "@example.com";

    assert!(!cache.is_suppressed(&addr).await.unwrap());
    cache
        .set_suppressed(&addr, "hard-bounce", None)
        .await
        .unwrap();
    assert!(cache.is_suppressed(&addr).await.unwrap());
    cache.remove(&addr).await.unwrap();
    assert!(!cache.is_suppressed(&addr).await.unwrap());
}

#[tokio::test]
async fn suppressor_trait_writes_through() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let cache = SuppressionCache::new(conn);
    let addr = unique("supp") + "@example.com";
    // Via the Suppressor trait (how ingestors use it).
    cache
        .suppress(&addr, "dsn:BadMailbox", Some(60))
        .await
        .unwrap();
    assert!(cache.is_suppressed(&addr).await.unwrap());
    cache.remove(&addr).await.unwrap();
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
