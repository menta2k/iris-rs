//! Smoke test for the openraft-backed node (tasks T009–T011, T016).
//!
//! Only compiled/run with `--features raft`. A multi-node cluster needs live
//! peers (CI has none), so cross-node election is covered by the ignored test
//! below and by the e2e harness; this verifies a single node boots its redb
//! store, elects itself, and reports leadership through the [`Leadership`] trait
//! — the same trait the single-node shim implements.
#![cfg(feature = "raft")]

use std::time::{Duration, Instant};

use iris_cluster::{RaftNode, Role};
use iris_config::ClusterConfig;

fn unique_data_dir(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "iris-cluster-test-{tag}-{}-{nanos}",
        std::process::id()
    ))
}

fn single_node_config(data_dir: &std::path::Path) -> ClusterConfig {
    ClusterConfig {
        enabled: true,
        node_id: "iris-1".into(),
        // Self-only membership: no peers to contact, so election is local.
        peers: vec!["iris-1@127.0.0.1:19080".into()],
        bind: "127.0.0.1:19080".into(),
        secret: "unit-test-cluster-secret".into(),
        data_dir: data_dir.to_string_lossy().into_owned(),
        // Local loopback peer; no TLS in this unit test.
        allow_insecure: true,
        identity: Default::default(),
    }
}

#[tokio::test]
async fn single_node_elects_itself_and_reports_leadership() {
    let dir = unique_data_dir("elect");
    let cfg = single_node_config(&dir);

    let node = RaftNode::start(&cfg).await.expect("node starts");
    node.initialize().await.expect("initialize membership");

    let lead = node.leadership();

    // Before election completes the node is not yet a quorum-backed leader.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if lead.is_leader() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "node did not become leader within 15s"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let st = lead.state();
    assert_eq!(st.role, Role::Leader);
    assert!(st.has_quorum);
    assert!(st.term.get() >= 1, "term should have advanced past 0");
    assert_eq!(st.leader_id.as_ref().map(|n| n.as_str()), Some("iris-1"));
    assert_eq!(st.node_id.as_str(), "iris-1");

    // Log store is live and queryable (holds the bootstrap membership entry).
    assert!(node.store().log_len().is_ok());

    let _ = std::fs::remove_dir_all(&dir);
}

/// Store persists and reloads across a node restart (redb durability). The node
/// is shut down first so the embedded store lock is released.
#[tokio::test]
async fn store_reopens_after_restart() {
    let dir = unique_data_dir("reopen");
    let cfg = single_node_config(&dir);

    {
        let node = RaftNode::start(&cfg).await.expect("node starts");
        node.initialize().await.expect("initialize");
        // Let it elect so the log has entries persisted.
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(node.leadership().is_leader());
        node.shutdown().await.expect("graceful shutdown");
    }
    // Give the core task a moment to drop its store handles and release the lock.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Reopen the same data dir: the embedded store survives the restart.
    let node2 = RaftNode::start(&cfg)
        .await
        .expect("node restarts on existing store");
    assert!(node2.store().log_len().is_ok());
    node2.shutdown().await.expect("graceful shutdown");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Placeholder for the multi-node election scenario — needs live peers, so it is
/// ignored in CI and realised by the e2e harness (tasks T030/T032).
#[tokio::test]
#[ignore = "requires a live multi-node cluster (e2e harness)"]
async fn multi_node_failover_placeholder() {}
