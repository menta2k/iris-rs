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
/// * `stored_epoch` / `stored_format` — the currently published `config_state`.
/// * `adopted_epoch` — this node's last fully-adopted epoch.
/// * `supported_format` — the max policy format this node's binary can render.
#[must_use]
pub fn reconcile_decision(
    stored_epoch: i64,
    stored_format: i32,
    adopted_epoch: i64,
    supported_format: i32,
) -> ReconcileDecision {
    // Per-node fencing: never adopt an epoch at or behind what we already have,
    // and never regress (a publish only ever advances the epoch).
    if stored_epoch <= adopted_epoch {
        return ReconcileDecision::UpToDate;
    }
    // Version skew during a rolling upgrade: an older binary must not render a
    // snapshot that needs a newer format — it would produce divergent policy.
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
        assert_eq!(reconcile_decision(5, 1, 4, 1), ReconcileDecision::Adopt);
    }

    #[test]
    fn stale_or_equal_epoch_is_up_to_date() {
        assert_eq!(reconcile_decision(4, 1, 4, 1), ReconcileDecision::UpToDate);
        assert_eq!(reconcile_decision(3, 1, 4, 1), ReconcileDecision::UpToDate);
    }

    #[test]
    fn newer_format_than_supported_is_incompatible() {
        assert_eq!(
            reconcile_decision(5, 2, 4, 1),
            ReconcileDecision::Incompatible
        );
    }

    #[test]
    fn newer_epoch_within_supported_format_adopts() {
        assert_eq!(reconcile_decision(5, 1, 4, 1), ReconcileDecision::Adopt);
        assert_eq!(reconcile_decision(5, 2, 4, 2), ReconcileDecision::Adopt);
    }

    #[test]
    fn stale_epoch_wins_even_if_format_incompatible() {
        // Fencing is checked first: we never touch anything for a non-newer epoch.
        assert_eq!(reconcile_decision(4, 9, 4, 1), ReconcileDecision::UpToDate);
    }
}
