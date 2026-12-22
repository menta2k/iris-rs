//! Fencing the config-apply path (research D4; data-model `config_state.epoch`).
//!
//! Applying configuration is gated on (a) being the quorum-backed leader and
//! (b) a monotonic epoch compare-and-set against the fenced commit point. The
//! fencing token is the current leadership [`Term`]: a deposed leader runs with
//! an older term, so its CAS is rejected and it cannot apply even if its code is
//! mid-flight.
//!
//! The fenced resource is abstracted as [`EpochStore`] — backed by the
//! `config_state.epoch` column in production (task T033) and by an in-memory
//! cell in unit tests — so the gate logic is testable without a database.

use async_trait::async_trait;

use crate::state::{Leadership, Term};
use iris_core::DomainError;

/// The fenced commit point. An implementation MUST accept `new_epoch` only when
/// it does not move the stored epoch backwards (i.e. `new_epoch >= current`),
/// persisting the maximum, and MUST report a rejection as `Ok(false)` — never an
/// error — so the caller can distinguish "fenced" from "store failure".
#[async_trait]
pub trait EpochStore: Send + Sync {
    /// Compare-and-set: persist `new_epoch` iff it is `>= current`, keeping the
    /// maximum. Returns `Ok(true)` when accepted, `Ok(false)` when rejected as
    /// stale, `Err` on a store failure.
    ///
    /// # Errors
    /// Returns a dependency error if the underlying store cannot be read/written.
    async fn compare_and_set(&self, new_epoch: u64) -> Result<bool, DomainError>;

    /// The currently stored epoch.
    ///
    /// # Errors
    /// Returns a dependency error if the store cannot be read.
    async fn current(&self) -> Result<u64, DomainError>;
}

/// Outcome of a fenced apply attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyGate {
    /// Apply may proceed; the enclosed [`Term`] is the fencing token stamped on
    /// the applied-config record.
    Granted(Term),
    /// This node is not the quorum-backed leader.
    NotLeader,
    /// Leader check passed locally but the epoch CAS was rejected as stale — the
    /// node has been superseded by a newer term.
    Fenced,
}

/// Gate a config apply: require quorum-backed leadership, then fence via the
/// epoch CAS using the current term as the token.
///
/// # Errors
/// Returns a dependency error only if the [`EpochStore`] itself fails; a stale
/// token is reported as [`ApplyGate::Fenced`], not an error.
pub async fn gate_apply<L: Leadership + ?Sized, S: EpochStore + ?Sized>(
    leadership: &L,
    store: &S,
) -> Result<ApplyGate, DomainError> {
    let st = leadership.state();
    if !st.is_leader() {
        return Ok(ApplyGate::NotLeader);
    }
    let token = st.term;
    if store.compare_and_set(token.get()).await? {
        Ok(ApplyGate::Granted(token))
    } else {
        Ok(ApplyGate::Fenced)
    }
}

/// Re-check, after a granted apply has run, whether a newer leader has overtaken
/// the fence in the meantime (security review LOW-2). [`gate_apply`] and the apply
/// itself are not one atomic step, so a leader deposed *during* the apply writes
/// its local MTA once at a now-stale term; that physical write cannot be undone,
/// but the overtake is observable here: the stored epoch has moved past the
/// `granted` token.
///
/// Returns `true` if the node was superseded mid-apply (caller should surface a
/// conflict and alert), `false` if the apply is still authoritative. A no-op for
/// single-node: the permanent-leader shim's epoch never advances.
///
/// # Errors
/// Returns a dependency error if the [`EpochStore`] cannot be read.
pub async fn superseded_during_apply<S: EpochStore + ?Sized>(
    store: &S,
    granted: Term,
) -> Result<bool, DomainError> {
    Ok(store.current().await? > granted.get())
}
