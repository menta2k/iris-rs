//! Spec 009 D4 — a `RedisHandle` can be created while Redis is down, connects
//! on first use, and is shared by every clone.

use std::time::{Duration, Instant};

use iris_redis::{Cache, RedisHandle};
use iris_testkit::{test_redis_url, unique, RedisProxy};

async fn redis_available() -> bool {
    iris_redis::connect(&test_redis_url()).await.is_ok()
}

#[tokio::test]
async fn handle_created_while_redis_is_down_connects_later() {
    if !redis_available().await {
        eprintln!("skipping: Redis not reachable (run docker compose up)");
        return;
    }
    let proxy = RedisProxy::stopped().await;
    let handle = RedisHandle::single(proxy.url());
    let clone = handle.clone();
    let cache = Cache::new(clone, unique("handle"));

    let started = Instant::now();
    assert!(cache.exists("k").await.is_err(), "nothing is listening yet");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a caller must not hang while Redis is down"
    );

    proxy.start().await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while cache.set("k", "v", None).await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the same handle connects once Redis is up");
    assert!(
        handle.get().await.is_ok(),
        "all clones share the connection"
    );
    cache.del("k").await.unwrap();
}

#[tokio::test]
async fn unreachable_cluster_reports_an_error_instead_of_hanging() {
    let proxy = RedisProxy::stopped().await;
    let handle = RedisHandle::cluster(vec![proxy.url()]);
    let res = tokio::time::timeout(Duration::from_secs(10), handle.get()).await;
    assert!(res.expect("bounded").is_err());

    let empty = RedisHandle::cluster(vec![]);
    assert!(empty.get().await.is_err(), "no seed nodes configured");
}

#[test]
fn debug_output_never_contains_the_password() {
    let h = RedisHandle::single("redis://:s3cret@10.0.0.1:6379/0");
    assert!(!format!("{h:?}").contains("s3cret"));
}
