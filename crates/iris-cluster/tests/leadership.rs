//! T005 — leadership state machine + newtypes. Written before the Raft node;
//! exercises the shim and the invariants the rest of the feature relies on.

use iris_cluster::{Leadership, LeadershipState, NodeId, PermanentLeader, Role, Term};

#[test]
fn term_is_monotonic() {
    let t = Term::ZERO;
    assert_eq!(t.get(), 0);
    assert_eq!(t.next().get(), 1);
    assert!(t < t.next());
    assert!(Term::new(5) > Term::new(4));
}

#[test]
fn node_id_roundtrips() {
    let n = NodeId::new("iris-2");
    assert_eq!(n.as_str(), "iris-2");
    assert_eq!(n.to_string(), "iris-2");
    assert_eq!(n, NodeId::new("iris-2"));
    assert_ne!(n, NodeId::new("iris-3"));
}

#[test]
fn permanent_leader_is_always_the_quorum_leader() {
    let lead = PermanentLeader::new("iris-1");
    assert!(lead.is_leader());
    let st = lead.state();
    assert_eq!(st.role, Role::Leader);
    assert_eq!(st.term, Term::new(1));
    assert!(st.has_quorum);
    assert_eq!(st.leader_id.as_ref().map(NodeId::as_str), Some("iris-1"));
}

#[test]
fn leader_without_quorum_is_not_a_leader() {
    // A node that still believes it is leader but has lost the majority MUST NOT
    // act as leader (no split-brain).
    let st = LeadershipState {
        node_id: NodeId::new("iris-1"),
        role: Role::Leader,
        term: Term::new(7),
        leader_id: Some(NodeId::new("iris-1")),
        has_quorum: false,
    };
    assert!(!st.is_leader(), "no quorum ⇒ not leader");
}

#[test]
fn follower_is_not_a_leader() {
    let st = LeadershipState {
        node_id: NodeId::new("iris-2"),
        role: Role::Follower,
        term: Term::new(7),
        leader_id: Some(NodeId::new("iris-1")),
        has_quorum: true,
    };
    assert!(!st.is_leader());
}
