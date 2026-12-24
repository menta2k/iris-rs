//! The per-node config-reconcile decision (spec 003 US1/US5, research D1/D3).
//!
//! Pure logic: given the published epoch/format in `config_state` and this node's
//! last-adopted epoch + supported policy format, decide whether to adopt. The I/O
//! worker that renders and installs lives in the composition layer (`iris-workers`)
//! — this stays dependency-free so the fencing + version-skew rules are unit-tested
//! in isolation.

/// What a node should do with the currently published config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileDecision {
    /// Already at or ahead of the published epoch — nothing to do (FR-005).
    UpToDate,
    /// This node's binary is too old to render the published snapshot; stay on the
    /// current policy and report incompatible rather than diverge (FR-026, D3).
    Incompatible,
    /// Adopt the published epoch: render locally and install.
    Adopt,
}

/// Decide the action for a node (research D1/D3; spec FR-005/FR-026).
///
/// * `stored_epoch` / `stored_format` / `stored_checksum` — the currently published
///   `config_state` (epoch, policy format, and content checksum).
/// * `adopted_epoch` — this node's last fully-adopted epoch.
/// * `adopted_checksum` — the content checksum this node last adopted (`None` before
///   it has adopted anything).
/// * `supported_format` — the max policy format this node's binary can render.
///
/// The config epoch is the leadership [`Term`](crate::state::Term): it is the apply-time
/// fencing token, so a leader that republishes CHANGED content without a re-election keeps
/// the SAME epoch. Keying adoption on the epoch alone (the original rule) therefore froze
/// such changes in place — they never reached the nodes. So adoption also triggers on
/// content drift: at the same epoch, a `stored_checksum` that differs from what the node
/// adopted means new content to install. The epoch still fences backwards moves (a lower
/// stored epoch is a deposed leader's stale write and is ignored).
#[must_use]
pub fn reconcile_decision(
    stored_epoch: i64,
    stored_format: i32,
    stored_checksum: &str,
    adopted_epoch: i64,
    adopted_checksum: Option<&str>,
    supported_format: i32,
) -> ReconcileDecision {
    // Never regress to an older epoch (a deposed leader's stale publish).
    if stored_epoch < adopted_epoch {
        return ReconcileDecision::UpToDate;
    }
    // At the SAME epoch, adopt only when the published content actually changed.
    // (A node that has adopted this epoch but has no recorded checksum baseline stays
    // put rather than re-adopt in a loop.)
    if stored_epoch == adopted_epoch {
        match adopted_checksum {
            Some(adopted) if adopted != stored_checksum => {} // drift → fall through to adopt
            _ => return ReconcileDecision::UpToDate,
        }
    }
    // Adopting (newer epoch, or same-epoch content drift): an older binary must not
    // render a snapshot that needs a newer format — it would diverge (D3, FR-026).
    if stored_format > supported_format {
        return ReconcileDecision::Incompatible;
    }
    ReconcileDecision::Adopt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adopts_a_newer_epoch() {
        assert_eq!(
            reconcile_decision(5, 1, "x", 4, Some("w"), 1),
            ReconcileDecision::Adopt
        );
    }

    #[test]
    fn stale_epoch_is_up_to_date() {
        // A lower stored epoch is a deposed leader's stale write — ignored.
        assert_eq!(
            reconcile_decision(3, 1, "x", 4, Some("w"), 1),
            ReconcileDecision::UpToDate
        );
    }

    #[test]
    fn same_epoch_same_checksum_is_up_to_date() {
        assert_eq!(
            reconcile_decision(4, 1, "same", 4, Some("same"), 1),
            ReconcileDecision::UpToDate
        );
    }

    #[test]
    fn same_epoch_drifted_checksum_adopts() {
        // The key fix: content republished under a stable leader keeps the epoch but
        // changes the checksum — the node must re-adopt it.
        assert_eq!(
            reconcile_decision(4, 1, "new", 4, Some("old"), 1),
            ReconcileDecision::Adopt
        );
    }

    #[test]
    fn same_epoch_no_baseline_is_up_to_date() {
        // Adopted this epoch but no recorded checksum: stay put, don't re-adopt in a loop.
        assert_eq!(
            reconcile_decision(4, 1, "whatever", 4, None, 1),
            ReconcileDecision::UpToDate
        );
    }

    #[test]
    fn first_adopt_from_zero() {
        // Startup: nothing adopted yet (epoch 0, no checksum), config published at 1.
        assert_eq!(
            reconcile_decision(1, 1, "c", 0, None, 1),
            ReconcileDecision::Adopt
        );
        // No config published yet (epoch 0 both sides) → nothing to do.
        assert_eq!(
            reconcile_decision(0, 1, "", 0, None, 1),
            ReconcileDecision::UpToDate
        );
    }

    #[test]
    fn newer_format_than_supported_is_incompatible() {
        assert_eq!(
            reconcile_decision(5, 2, "x", 4, Some("w"), 1),
            ReconcileDecision::Incompatible
        );
    }

    #[test]
    fn drifted_checksum_with_incompatible_format_is_incompatible() {
        // Same-epoch drift still respects version skew before adopting.
        assert_eq!(
            reconcile_decision(4, 2, "new", 4, Some("old"), 1),
            ReconcileDecision::Incompatible
        );
    }

    #[test]
    fn newer_epoch_within_supported_format_adopts() {
        assert_eq!(
            reconcile_decision(5, 1, "x", 4, Some("w"), 1),
            ReconcileDecision::Adopt
        );
        assert_eq!(
            reconcile_decision(5, 2, "x", 4, Some("w"), 2),
            ReconcileDecision::Adopt
        );
    }

    #[test]
    fn stale_epoch_wins_even_if_format_incompatible() {
        // Fencing is checked first: we never touch anything for an older epoch.
        assert_eq!(
            reconcile_decision(3, 9, "x", 4, Some("w"), 1),
            ReconcileDecision::UpToDate
        );
    }
}
