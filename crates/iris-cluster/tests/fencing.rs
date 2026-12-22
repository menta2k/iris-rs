//! T006 — apply-guard fencing (data-model `config_state.epoch`). Verifies that
//! only the quorum-backed leader applies, and that a stale (older-term) leader
//! is fenced by the epoch compare-and-set.

use std::sync::Mutex;

use async_trait::async_trait;
use iris_cluster::{
    gate_apply, ApplyGate, EpochStore, Leadership, LeadershipState, NodeId, Role, Term,
};
use iris_core::DomainError;

/// In-memory stand-in for the `config_state.epoch` fenced commit point.
/// `Mutex` (not `Cell`) so it is `Sync` for the async trait's `Send` futures.
struct MemEpoch {
    cur: Mutex<u64>,
}
impl MemEpoch {
    fn new(start: u64) -> Self {
        Self {
            cur: Mutex::new(start),
        }
    }
}
#[async_trait]
impl EpochStore for MemEpoch {
    async fn compare_and_set(&self, new_epoch: u64) -> Result<bool, DomainError> {
        let mut cur = self.cur.lock().unwrap();
        if new_epoch >= *cur {
            *cur = new_epoch;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    async fn current(&self) -> Result<u64, DomainError> {
        Ok(*self.cur.lock().unwrap())
    }
}

/// Configurable fake leadership for the fencing tests.
struct FakeLeader {
    role: Role,
    term: Term,
    has_quorum: bool,
}
impl Leadership for FakeLeader {
    fn state(&self) -> LeadershipState {
        LeadershipState {
            node_id: NodeId::new("iris-x"),
            role: self.role,
            term: self.term,
            leader_id: Some(NodeId::new("iris-x")),
            has_quorum: self.has_quorum,
        }
    }
}

#[tokio::test]
async fn quorum_leader_is_granted_and_advances_epoch() {
    let store = MemEpoch::new(0);
    let lead = FakeLeader {
        role: Role::Leader,
        term: Term::new(5),
        has_quorum: true,
    };
    assert_eq!(
        gate_apply(&lead, &store).await.unwrap(),
        ApplyGate::Granted(Term::new(5))
    );
    assert_eq!(store.current().await.unwrap(), 5);
}

#[tokio::test]
async fn non_leader_is_refused() {
    let store = MemEpoch::new(0);
    let follower = FakeLeader {
        role: Role::Follower,
        term: Term::new(5),
        has_quorum: true,
    };
    assert_eq!(
        gate_apply(&follower, &store).await.unwrap(),
        ApplyGate::NotLeader
    );
    assert_eq!(
        store.current().await.unwrap(),
        0,
        "a refused apply must not touch the epoch"
    );
}

#[tokio::test]
async fn leader_without_quorum_is_refused() {
    let store = MemEpoch::new(0);
    let lead = FakeLeader {
        role: Role::Leader,
        term: Term::new(5),
        has_quorum: false,
    };
    assert_eq!(
        gate_apply(&lead, &store).await.unwrap(),
        ApplyGate::NotLeader
    );
}

#[tokio::test]
async fn stale_leader_is_fenced() {
    // The cluster has advanced to term 5 (store at 5). A deposed leader still
    // running at term 3 must be fenced.
    let store = MemEpoch::new(5);
    let stale = FakeLeader {
        role: Role::Leader,
        term: Term::new(3),
        has_quorum: true,
    };
    assert_eq!(gate_apply(&stale, &store).await.unwrap(), ApplyGate::Fenced);
    assert_eq!(
        store.current().await.unwrap(),
        5,
        "a fenced apply must not move the epoch back"
    );
}

#[tokio::test]
async fn same_term_reapply_is_allowed() {
    let store = MemEpoch::new(5);
    let lead = FakeLeader {
        role: Role::Leader,
        term: Term::new(5),
        has_quorum: true,
    };
    assert_eq!(
        gate_apply(&lead, &store).await.unwrap(),
        ApplyGate::Granted(Term::new(5))
    );
}

#[tokio::test]
async fn supersession_during_apply_is_detected() {
    // LOW-2: a leader is granted at term 5 (store advances to 5), then applies.
    // While it is applying, a newer leader (term 6) wins and bumps the epoch.
    let store = MemEpoch::new(0);
    let lead = FakeLeader {
        role: Role::Leader,
        term: Term::new(5),
        has_quorum: true,
    };
    let ApplyGate::Granted(token) = gate_apply(&lead, &store).await.unwrap() else {
        panic!("quorum leader should be granted");
    };

    // Not yet superseded: the epoch is still at our granted term.
    assert!(
        !iris_cluster::superseded_during_apply(&store, token)
            .await
            .unwrap(),
        "no newer leader yet ⇒ still authoritative"
    );

    // A newer leader (term 6) performs its own CAS mid-apply.
    assert!(store.compare_and_set(6).await.unwrap());

    assert!(
        iris_cluster::superseded_during_apply(&store, token)
            .await
            .unwrap(),
        "epoch advanced past our token ⇒ we were superseded mid-apply"
    );
}
