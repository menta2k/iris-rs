//! T006 — apply-guard fencing (data-model `config_state.epoch`). Verifies that
//! only the quorum-backed leader applies, and that a stale (older-term) leader
//! is fenced by the epoch compare-and-set.

use std::cell::Cell;

use iris_cluster::{gate_apply, ApplyGate, EpochStore, Leadership, LeadershipState, NodeId, Role, Term};
use iris_core::DomainError;

/// In-memory stand-in for the `config_state.epoch` fenced commit point.
struct MemEpoch {
    cur: Cell<u64>,
}
impl MemEpoch {
    fn new(start: u64) -> Self {
        Self { cur: Cell::new(start) }
    }
}
impl EpochStore for MemEpoch {
    fn compare_and_set(&self, new_epoch: u64) -> Result<bool, DomainError> {
        if new_epoch >= self.cur.get() {
            self.cur.set(new_epoch);
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn current(&self) -> Result<u64, DomainError> {
        Ok(self.cur.get())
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

#[test]
fn quorum_leader_is_granted_and_advances_epoch() {
    let store = MemEpoch::new(0);
    let lead = FakeLeader { role: Role::Leader, term: Term::new(5), has_quorum: true };
    assert_eq!(gate_apply(&lead, &store).unwrap(), ApplyGate::Granted(Term::new(5)));
    assert_eq!(store.current().unwrap(), 5);
}

#[test]
fn non_leader_is_refused() {
    let store = MemEpoch::new(0);
    let follower = FakeLeader { role: Role::Follower, term: Term::new(5), has_quorum: true };
    assert_eq!(gate_apply(&follower, &store).unwrap(), ApplyGate::NotLeader);
    assert_eq!(store.current().unwrap(), 0, "a refused apply must not touch the epoch");
}

#[test]
fn leader_without_quorum_is_refused() {
    let store = MemEpoch::new(0);
    let lead = FakeLeader { role: Role::Leader, term: Term::new(5), has_quorum: false };
    assert_eq!(gate_apply(&lead, &store).unwrap(), ApplyGate::NotLeader);
}

#[test]
fn stale_leader_is_fenced() {
    // The cluster has advanced to term 5 (store at 5). A deposed leader still
    // running at term 3 must be fenced.
    let store = MemEpoch::new(5);
    let stale = FakeLeader { role: Role::Leader, term: Term::new(3), has_quorum: true };
    assert_eq!(gate_apply(&stale, &store).unwrap(), ApplyGate::Fenced);
    assert_eq!(store.current().unwrap(), 5, "a fenced apply must not move the epoch back");
}

#[test]
fn same_term_reapply_is_allowed() {
    let store = MemEpoch::new(5);
    let lead = FakeLeader { role: Role::Leader, term: Term::new(5), has_quorum: true };
    assert_eq!(gate_apply(&lead, &store).unwrap(), ApplyGate::Granted(Term::new(5)));
}
