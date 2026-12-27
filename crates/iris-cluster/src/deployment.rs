//! What happens next when a configuration goes through the cluster node by node (spec 017).
//! Pure: the leader's job reads the state, asks this, and writes the answer.

use chrono::{DateTime, Duration, Utc};
use iris_core::deployment::{Deployment, NodePresence, Step, Turn, TurnState};

/// For a node to have the configuration.
const INSTALL_MINUTES: i64 = 5;
/// For KumoMTA to answer after that. If it could not load the policy before, it says so for
/// up to 70 seconds after it got a good one.
const FIRST_ANSWER_SECS: i64 = 120;
/// Between two answers.
const ANSWER_SECS: i64 = 60;

#[must_use]
pub fn next_step(d: &Deployment, nodes: &[NodePresence], now: DateTime<Utc>) -> Step {
    let stop = |turn: &Turn, reason: &str| Step::Stop {
        node: turn.node_id.clone(),
        from: turn.state,
        reason: format!("{}: {reason}", turn.node_id),
    };
    let find = |state| d.nodes.iter().find(|t| t.state == state);
    if let Some(turn) = find(TurnState::Failed) {
        return stop(turn, turn.error.as_deref().unwrap_or("failed"));
    }
    if let Some(turn) = find(TurnState::Installing) {
        let started = turn.started_at.unwrap_or(now);
        return if now - started > Duration::minutes(INSTALL_MINUTES) {
            stop(turn, "does not have the configuration after 5 minutes")
        } else {
            Step::Wait
        };
    }
    if let Some(turn) = find(TurnState::Checking) {
        return checking(turn, d.soak_secs, now)
            .unwrap_or_else(|| stop(turn, "KumoMTA does not answer, or Iris does not run there"));
    }
    let Some(turn) = find(TurnState::Waiting) else {
        return Step::Done;
    };
    match nodes.iter().find(|n| n.node_id == turn.node_id) {
        Some(n) if n.answers => Step::Start(turn.node_id.clone()),
        Some(n) if n.maintenance => Step::Skip {
            node: turn.node_id.clone(),
            note: "off and in maintenance; gets the configuration when it is back".into(),
        },
        Some(_) => stop(turn, "Iris on this node does not answer"),
        None => stop(turn, "is not registered any more"),
    }
}

/// `None` if there was no answer for too long.
fn checking(turn: &Turn, soak_secs: i32, now: DateTime<Utc>) -> Option<Step> {
    if let (Some(since), Some(last)) = (turn.healthy_since, turn.checked_at) {
        if last - since >= Duration::seconds(soak_secs.into()) {
            return Some(Step::Finish(turn.node_id.clone()));
        }
    }
    let (last, limit) = match turn.checked_at {
        Some(last) => (last, ANSWER_SECS),
        None => (turn.installed_at.unwrap_or(now), FIRST_ANSWER_SECS),
    };
    (now - last <= Duration::seconds(limit)).then_some(Step::Wait)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iris_core::deployment::DeploymentState;

    fn ago(secs: i64) -> Option<DateTime<Utc>> {
        Some(DateTime::UNIX_EPOCH - Duration::seconds(secs))
    }

    fn turn(node: &str, state: TurnState) -> Turn {
        Turn {
            node_id: node.into(),
            state,
            started_at: None,
            installed_at: None,
            healthy_since: None,
            checked_at: None,
            finished_at: None,
            error: None,
        }
    }

    /// `(maintenance, answers)` of `b`; everything else is well.
    fn step(first: Turn, second: TurnState, b: (bool, bool)) -> Step {
        let d = Deployment {
            id: 1,
            version: 2,
            previous_version: Some(1),
            state: DeploymentState::Running,
            soak_secs: 30,
            reason: None,
            created_by: "me".into(),
            created_at: DateTime::UNIX_EPOCH,
            finished_at: None,
            nodes: vec![first, turn("b", second)],
        };
        let node = |id: &str, (maintenance, answers)| NodePresence {
            node_id: id.into(),
            maintenance,
            answers,
        };
        let nodes = [node("a", (false, true)), node("b", b)];
        next_step(&d, &nodes, DateTime::UNIX_EPOCH)
    }

    fn reason(step: Step) -> String {
        match step {
            Step::Stop { reason, .. } => reason,
            other => panic!("{other:?}"),
        }
    }

    const FINE: (bool, bool) = (false, true);

    #[test]
    fn nodes_take_turns() {
        use TurnState::{Checking, Done, Excluded, Installing, Skipped, Waiting};
        assert_eq!(
            step(turn("a", Waiting), Waiting, FINE),
            Step::Start("a".into())
        );
        let installing = |secs| Turn {
            started_at: ago(secs),
            ..turn("a", Installing)
        };
        assert_eq!(step(installing(299), Waiting, FINE), Step::Wait);
        let checking = |since, last| Turn {
            installed_at: ago(50),
            healthy_since: since,
            checked_at: last,
            ..turn("a", Checking)
        };
        assert_eq!(step(checking(None, None), Waiting, FINE), Step::Wait);
        assert_eq!(step(checking(ago(29), ago(0)), Waiting, FINE), Step::Wait);
        assert_eq!(
            step(checking(ago(31), ago(1)), Waiting, FINE),
            Step::Finish("a".into())
        );
        for state in [Done, Skipped, Excluded] {
            assert_eq!(
                step(turn("a", state), Waiting, FINE),
                Step::Start("b".into())
            );
            assert_eq!(step(turn("a", state), state, FINE), Step::Done);
        }
    }

    #[test]
    fn it_stops_at_the_first_problem() {
        use TurnState::{Checking, Done, Failed, Installing, Waiting};
        let failed = Turn {
            error: Some("no key".into()),
            ..turn("a", Failed)
        };
        assert_eq!(reason(step(failed, Waiting, FINE)), "a: no key");
        let late = Turn {
            started_at: ago(301),
            ..turn("a", Installing)
        };
        assert!(reason(step(late, Waiting, FINE)).contains("5 minutes"));
        for (installed, last) in [(ago(121), None), (ago(90), ago(61))] {
            let silent = Turn {
                installed_at: installed,
                healthy_since: last,
                checked_at: last,
                ..turn("a", Checking)
            };
            assert!(reason(step(silent, Waiting, FINE)).contains("does not answer"));
        }
        assert!(reason(step(turn("a", Done), Waiting, (false, false))).starts_with("b: "));
    }

    #[test]
    fn only_a_node_in_maintenance_may_be_off() {
        use TurnState::{Done, Waiting};
        assert!(matches!(
            step(turn("a", Done), Waiting, (true, false)),
            Step::Skip { node, .. } if node == "b"
        ));
        assert_eq!(
            step(turn("a", Done), Waiting, (true, true)),
            Step::Start("b".into())
        );
    }
}
