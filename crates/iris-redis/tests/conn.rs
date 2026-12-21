//! Connection-mode tests. The empty-seeds case needs no live infra; the real
//! cluster round-trip is `#[ignore]` since CI has no cluster.

use iris_redis::{connect_cluster, IrisConn};

#[tokio::test]
async fn connect_cluster_rejects_empty_seed_list() {
    // No seeds configured must fail fast, not hang or panic.
    let err = connect_cluster(Vec::new()).await.unwrap_err();
    assert!(err.to_string().to_lowercase().contains("seed"));
}

/// Requires a live sharded cluster reachable at the comma-separated
/// `IRIS_TEST_CLUSTER_ADDRS` seeds (e.g. `127.0.0.1:7000,127.0.0.1:7001`).
/// Ignored by default so the standard `cargo test` run needs no cluster.
#[tokio::test]
#[ignore = "requires a live redis/valkey cluster"]
async fn cluster_connection_roundtrip() {
    let addrs = std::env::var("IRIS_TEST_CLUSTER_ADDRS")
        .unwrap_or_else(|_| "127.0.0.1:7000,127.0.0.1:7001,127.0.0.1:7002".to_string());
    let nodes: Vec<String> = addrs
        .split(',')
        .map(|s| format!("redis://{}", s.trim()))
        .collect();
    let conn = connect_cluster(nodes).await.expect("cluster connect");
    assert!(matches!(conn, IrisConn::Cluster(_)));
}
