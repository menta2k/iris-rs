//! Arithmetic shared by the read-only limits view, warm-up worker and renderer.

/// Refill and burst for one allocation under the worker's daily allowance.
/// The burst is separate from the refill and is never a remaining balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WarmupRate {
    pub refill_per_day: i32,
    pub burst: i32,
}

const BURSTS_PER_DAY: i32 = 24;

impl WarmupRate {
    #[must_use]
    pub fn from_daily(daily: i32, parts: usize) -> Self {
        let parts = i32::try_from(parts.max(1)).unwrap_or(i32::MAX);
        let own = (daily / parts).max(1);
        let burst = (own / BURSTS_PER_DAY).max(1);
        Self {
            refill_per_day: (own - burst).max(1),
            burst,
        }
    }
}

/// A node in maintenance still participates. The caller counts all registered
/// nodes and can assert sharing only after checking the relevant snapshots.
#[must_use]
pub fn allocation_parts(participants: usize, all_shared: bool) -> usize {
    if all_shared {
        1
    } else {
        participants.max(1)
    }
}

/// Matches the flag consumed by the warm-up worker.
#[must_use]
pub fn shares_limits(snapshot: &serde_json::Value) -> bool {
    snapshot["global"]["cluster_throttles"] == true
}
