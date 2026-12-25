//! Rolling-restart coordination (spec 003 US6, FR-022/023, research D8).
//!
//! A listener change flips a node's `init_checksum`, which forces a kumod
//! **restart** (dropping in-flight SMTP on that node). If every node restarted at
//! once, cluster-wide intake would dip. So restart-class installs serialize: at
//! most one node restarts at a time, health-checked between, and the rollout halts
//! if a node fails to come back healthy. Reload-only changes (content changed but
//! `init_checksum` unchanged) skip serialization entirely.
//!
//! Postgres (the shared source of truth) is the coordination substrate: a node
//! marks itself `restarting` in `cluster_nodes` for the duration, so peers can see
//! the slot is taken. This module is the pure decision layer; the reconcile worker
//! drives it against the registry.

/// Whether an install needs a restart (init-block changed) or just a reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallClass {
    /// Content changed but the init block did not — kumod reloads, no intake gap.
    ReloadOnly,
    /// The init block (listeners) changed — kumod must restart.
    Restart,
}

/// Classify an install from this node's previously-installed init checksum and the
/// newly-rendered one. A first install (no previous) is restart-class.
#[must_use]
pub fn classify(prev_init_checksum: Option<&str>, new_init_checksum: &str) -> InstallClass {
    match prev_init_checksum {
        Some(prev) if prev == new_init_checksum => InstallClass::ReloadOnly,
        _ => InstallClass::Restart,
    }
}

/// The decision for a node that wants to perform a restart-class install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RolloutGate {
    /// No peer is restarting and none is unhealthy — take the slot and restart.
    Proceed,
    /// A peer holds the restart slot; wait and retry on the next reconcile.
    WaitForPeer { peer: String },
    /// A peer is down (failed health mid-rollout); halt rather than compound the
    /// outage. The operator reconciles the failed node first.
    Halted { unhealthy: String },
}

/// Decide whether this node may restart now, given every OTHER node's `(node_id,
/// status)` (this node excluded by the caller). Order of precedence: a `down`
/// peer halts the rollout; otherwise a `restarting` peer means wait; otherwise
/// proceed. Deterministic (peers sorted by id) so the message is stable.
#[must_use]
pub fn restart_gate(others: &[(String, String)]) -> RolloutGate {
    let mut sorted: Vec<&(String, String)> = others.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some((id, _)) = sorted.iter().find(|(_, s)| s == "down") {
        return RolloutGate::Halted {
            unhealthy: id.clone(),
        };
    }
    if let Some((id, _)) = sorted.iter().find(|(_, s)| s == "restarting") {
        return RolloutGate::WaitForPeer { peer: id.clone() };
    }
    RolloutGate::Proceed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_reload_vs_restart() {
        assert_eq!(classify(Some("abc"), "abc"), InstallClass::ReloadOnly);
        assert_eq!(classify(Some("abc"), "xyz"), InstallClass::Restart);
        assert_eq!(
            classify(None, "abc"),
            InstallClass::Restart,
            "first install restarts"
        );
    }

    #[test]
    fn gate_proceeds_when_no_peer_restarting_or_down() {
        let others = vec![
            ("iris-2".to_string(), "active".to_string()),
            ("iris-3".to_string(), "catching_up".to_string()),
        ];
        assert_eq!(restart_gate(&others), RolloutGate::Proceed);
    }

    #[test]
    fn gate_waits_while_a_peer_is_restarting() {
        let others = vec![
            ("iris-2".to_string(), "restarting".to_string()),
            ("iris-3".to_string(), "active".to_string()),
        ];
        assert_eq!(
            restart_gate(&others),
            RolloutGate::WaitForPeer {
                peer: "iris-2".into()
            }
        );
    }

    #[test]
    fn gate_halts_when_a_peer_is_down() {
        // down takes precedence over restarting.
        let others = vec![
            ("iris-2".to_string(), "restarting".to_string()),
            ("iris-3".to_string(), "down".to_string()),
        ];
        assert_eq!(
            restart_gate(&others),
            RolloutGate::Halted {
                unhealthy: "iris-3".into()
            }
        );
    }

    #[test]
    fn empty_cluster_proceeds() {
        assert_eq!(restart_gate(&[]), RolloutGate::Proceed);
    }
}
