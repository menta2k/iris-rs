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

/// Decisions about the database survive a restart, and an old one is refused.
#[tokio::test]
async fn decisions_about_the_database_are_kept() {
    use iris_cluster::switch::Change;
    let dir = unique_data_dir("decisions");
    let cfg = single_node_config(&dir);
    let promote = |number| Change::Promote {
        number,
        server: "10.0.0.2:5432".into(),
        base: 1,
    };
    let node = RaftNode::start(&cfg).await.unwrap();
    node.initialize().await.unwrap();
    let decisions = node.decisions();
    let end = Instant::now() + Duration::from_secs(15);
    while !node.leadership().is_leader() {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(decisions.add(Change::Auto(true)).await.unwrap());
    assert!(decisions.add(promote(1)).await.unwrap());
    assert!(!decisions.add(promote(1)).await.unwrap());
    let sure = decisions.sure().await.unwrap();
    assert_eq!(sure.pending(), Some("10.0.0.2:5432"));
    drop(decisions);
    node.shutdown().await.unwrap();
    drop(node);
    let store = iris_cluster::raft::RedbStore::open(dir.join("raft.redb"));
    let again = store.unwrap().decisions().unwrap();
    assert_eq!(again, sure);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Three nodes in this process.
async fn three(tag: &str) -> (Vec<RaftNode>, Vec<ClusterConfig>) {
    let mut listeners = vec![];
    for _ in 0..3 {
        listeners.push(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    }
    let peers: Vec<String> = listeners
        .iter()
        .enumerate()
        .map(|(i, l)| format!("n{i}@{}", l.local_addr().unwrap()))
        .collect();
    let (mut nodes, mut configs) = (vec![], vec![]);
    for (i, listener) in listeners.into_iter().enumerate() {
        let mut cfg = single_node_config(&unique_data_dir(&format!("{tag}{i}")));
        cfg.node_id = format!("n{i}");
        cfg.peers = peers.clone();
        let node = RaftNode::start(&cfg).await.unwrap();
        let app = node.rpc_router();
        tokio::spawn(async move { axum::serve(listener, app).await });
        nodes.push(node);
        configs.push(cfg);
    }
    nodes[0].initialize().await.unwrap();
    (nodes, configs)
}

async fn leader(nodes: &[RaftNode]) -> usize {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(i) = nodes.iter().position(|n| n.leadership().is_leader()) {
            return i;
        }
        assert!(Instant::now() < end, "no leader");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn the_leader_role_can_be_handed_over() {
    let (nodes, configs) = three("handover").await;
    for _ in 0..2 {
        let old = leader(&nodes).await;
        let to = (old + 1) % 3;
        assert!(
            nodes[to].hand_over_to("n0").await.is_err(),
            "not the leader"
        );
        nodes[old].hand_over_to(&format!("n{to}")).await.unwrap();
        let end = Instant::now() + Duration::from_secs(8);
        while !nodes[to].leadership().is_leader() {
            assert!(Instant::now() < end, "n{to} did not become the leader");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Everything works again, for the next one.
        tokio::time::sleep(Duration::from_secs(6)).await;
        assert_eq!(leader(&nodes).await, to);
    }
    for (node, cfg) in nodes.iter().zip(&configs) {
        node.shutdown().await.unwrap();
        std::fs::remove_dir_all(&cfg.data_dir).unwrap();
    }
}

#[tokio::test]
async fn commands_reach_the_leader_through_any_node() {
    use iris_cluster::raft::{Ask, NodePeers};
    use iris_cluster::switch::Change;
    let (nodes, configs) = three("commands").await;
    let lead = leader(&nodes).await;
    let all = NodePeers::all(&configs[(lead + 1) % 3]).unwrap();
    let on = all.ask_leader(&Ask::Add(Change::Auto(true))).await.unwrap();
    assert!(on.auto);
    let promote = Ask::Add(Change::Promote {
        number: 1,
        server: "b".into(),
        base: 1,
    });
    assert!(all.ask_leader(&promote).await.unwrap().pending().is_some());
    assert!(all.ask_leader(&promote).await.is_err(), "refused");
    assert_eq!(all.newest().await.unwrap().number, 1);
    assert!(!nodes[lead].decisions().asked());
    all.ask_leader(&Ask::Switch).await.unwrap();
    assert!(nodes[lead].decisions().asked() && !nodes[lead].decisions().asked());
    let mut wrong = configs[0].clone();
    wrong.secret = "another-secret-of-the-same-length".into();
    let wrong = NodePeers::all(&wrong).unwrap();
    assert!(wrong.newest().await.is_none(), "another secret");
    for (node, cfg) in nodes.iter().zip(&configs) {
        node.shutdown().await.unwrap();
        std::fs::remove_dir_all(&cfg.data_dir).unwrap();
    }
}
