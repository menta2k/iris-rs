//! When the leader moves the database to another server, and to which one (spec 033). Only the
//! rules; the steps on the servers are in `iris_db::switch`.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use iris_core::DomainError;
use serde::{Deserialize, Serialize};

use crate::database::PeerAnswer;

/// A restart of PostgreSQL takes less.
pub const LOST_FOR: Duration = Duration::from_secs(15);

/// A connection starts the repair of the database server on this node, as root.
pub const REPAIR_SOCKET: &str = "/run/iris-database-repair.sock";

/// What the nodes have decided together. Part of the replicated state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decisions {
    /// Whether the leader may switch by itself.
    pub auto: bool,
    /// Rises by one with each switch.
    pub number: u64,
    /// The address of the server that became the primary with `number`.
    pub server: String,
    /// The timeline of the primary before that. Only a server with its data may be promoted.
    #[serde(default)]
    pub base: i32,
    /// The last switch that is complete.
    pub done: u64,
    /// Rises with each change, so that of two states the newer one is known.
    #[serde(default)]
    pub entry: u64,
}

impl Decisions {
    /// The server whose promotion has been decided but is not known to be complete. Until then
    /// no server is used: the one before may confirm nothing any more.
    #[must_use]
    pub fn pending(&self) -> Option<&str> {
        (self.auto && self.number > self.done).then_some(self.server.as_str())
    }

    /// `false`: refused, because another decision came first.
    pub fn apply(&mut self, change: &Change) -> bool {
        let changed = self.change(change);
        if changed && *change != Change::Check {
            self.entry += 1;
        }
        changed
    }

    fn change(&mut self, change: &Change) -> bool {
        match change {
            Change::Auto(on) => {
                if self.pending().is_some() {
                    return false;
                }
                self.auto = *on;
                true
            }
            Change::Promote {
                number,
                server,
                base,
            } => {
                if !self.auto || self.pending().is_some() || *number != self.number + 1 {
                    return false;
                }
                self.number = *number;
                self.server.clone_from(server);
                self.base = *base;
                true
            }
            Change::Off => {
                self.auto = false;
                self.done = self.number;
                true
            }
            Change::Check => true,
            Change::Done(number) => {
                if *number != self.number {
                    return false;
                }
                self.done = *number;
                true
            }
        }
    }
}

/// An entry of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Auto(bool),
    Promote {
        number: u64,
        server: String,
        base: i32,
    },
    Done(u64),
    /// Off, also in the middle of a switch: a person decides from now on.
    Off,
    /// Changes nothing, see [`DatabaseDecisions::sure`].
    Check,
}

/// The replicated decisions. Only the leader can add one.
#[async_trait]
pub trait DatabaseDecisions: Send + Sync {
    /// As far as this node knows.
    fn now(&self) -> Result<Decisions, DomainError>;

    /// Stores it on more than half of the nodes. `false`: another decision came first.
    async fn add(&self, change: Change) -> Result<bool, DomainError>;

    /// Whether somebody has asked for a planned switch since the last call.
    fn asked(&self) -> bool {
        false
    }

    /// Lets another node become the leader instead of this one.
    async fn hand_over(&self, to: &str) -> Result<(), DomainError> {
        Err(DomainError::conflict(format!("{to} is not in a cluster")))
    }

    /// The decisions, once it is certain that no earlier one can still be added: one that seemed
    /// to fail may only have been late. Needed before each change of a server.
    async fn sure(&self) -> Result<Decisions, DomainError> {
        self.add(Change::Check).await?;
        self.now()
    }
}

/// Whether more than half of the nodes say that they do not reach the primary. A node that does
/// not answer says nothing.
#[must_use]
pub fn lost(known: i32, here: Option<i32>, answers: &[(String, Option<PeerAnswer>)]) -> bool {
    let reaches = |r: Option<i32>| r.is_some_and(|timeline| timeline >= known);
    let others = answers.iter().filter_map(|(_, a)| a.as_ref());
    let without = others.filter(|a| !reaches(a.reaches)).count() + usize::from(!reaches(here));
    without * 2 > answers.len() + 1
}

/// For how long the primary has been lost without a break.
#[derive(Debug, Default)]
pub struct Watch(Option<Instant>);

impl Watch {
    /// Whether it is time to switch.
    pub fn look(&mut self, lost: bool, now: Instant) -> bool {
        if !lost {
            self.0 = None;
            return false;
        }
        now.duration_since(*self.0.get_or_insert(now)) >= LOST_FOR
    }
}

/// How much a standby has, once it gets nothing more. In this order: positions of different
/// timelines cannot be compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Has {
    /// The timeline that the last primary whose data it has wrote into the database.
    pub timeline: i32,
    pub position: i64,
}

/// The standby to promote: the index of the one with the most data.
///
/// # Errors
/// Returns why nothing can be switched. `standbys`: all servers apart from the primary; `None`
/// is one that does not answer. It may have the only copy of a confirmed write, or let the old
/// primary confirm more.
pub fn choose(standbys: &[(usize, Option<Has>)]) -> Result<usize, String> {
    if standbys.len() < 2 {
        return Err("three database servers are needed".into());
    }
    let mut best: Option<(usize, Has)> = None;
    for (server, has) in standbys {
        let has = has.ok_or("one of the two standbys does not answer")?;
        if best.is_none_or(|(_, b)| has > b) {
            best = Some((*server, has));
        }
    }
    best.map(|(server, _)| server)
        .ok_or_else(|| "there is no standby".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn promote(number: u64, server: &str) -> Change {
        Change::Promote {
            number,
            server: server.into(),
            base: 1,
        }
    }

    #[test]
    fn one_decision_after_the_other() {
        let mut d = Decisions::default();
        assert!(!d.apply(&promote(1, "b")), "it is off");
        assert!(d.apply(&Change::Auto(true)));
        assert!(!d.apply(&promote(2, "b")), "a number is missing");
        assert!(d.apply(&promote(1, "b")));
        assert_eq!(d.pending(), Some("b"));
        assert!(!d.apply(&promote(1, "c")), "an old leader");
        assert!(!d.apply(&promote(2, "c")), "the first is not complete");
        assert!(!d.apply(&Change::Auto(false)), "not in the middle");
        assert!(!d.apply(&Change::Done(2)));
        assert!(d.apply(&Change::Done(1)));
        assert_eq!(d.pending(), None);
        assert!(!d.apply(&promote(1, "c")), "repeated");
        assert!(d.apply(&promote(2, "c")));
        assert_eq!(d.server, "c");
        assert_eq!(d.entry, 4);
        assert!(d.apply(&Change::Check));
        assert_eq!(d.entry, 4, "it changes nothing");
        assert!(d.apply(&Change::Off));
        assert!(!d.auto && d.pending().is_none());
        assert!(d.apply(&Change::Auto(true)));
        assert_eq!(d.pending(), None, "the old decision stays over");
    }

    #[test]
    fn more_than_half_must_have_lost_it() {
        let node = |reaches: Option<Option<i32>>| {
            let answer = reaches.map(|reaches| PeerAnswer {
                timeline: 3,
                reaches,
                switches: true,
                helper: true,
            });
            (String::new(), answer)
        };
        let (lost_it, has_it, silent) = (node(Some(None)), node(Some(Some(3))), node(None));
        let outdated = node(Some(Some(2)));
        assert!(lost(3, None, &[lost_it.clone(), silent.clone()]));
        assert!(lost(3, None, &[lost_it.clone(), has_it.clone()]));
        assert!(lost(3, None, &[outdated, silent.clone()]));
        assert!(
            !lost(3, None, &[has_it.clone(), has_it.clone()]),
            "only here"
        );
        assert!(!lost(3, None, &[has_it, silent.clone()]));
        assert!(!lost(3, None, &[silent.clone(), silent]), "cut off");
        assert!(!lost(3, Some(3), &[lost_it.clone(), node(None)]));
        assert!(lost(3, Some(3), &[lost_it.clone(), lost_it]));
    }

    #[test]
    fn a_short_break_is_no_loss() {
        let (mut watch, t) = (Watch::default(), Instant::now());
        let at = |s: u64| t + Duration::from_secs(s);
        assert!(!watch.look(true, at(0)));
        assert!(!watch.look(true, at(14)));
        assert!(!watch.look(false, at(14)));
        assert!(!watch.look(true, at(16)), "it starts again");
        assert!(!watch.look(true, at(30)));
        assert!(watch.look(true, at(31)));
    }

    #[test]
    fn the_standby_with_the_most_data() {
        let has = |timeline, position| Some(Has { timeline, position });
        assert_eq!(choose(&[(0, has(1, 5)), (2, has(1, 9))]), Ok(2));
        assert_eq!(
            choose(&[(0, has(2, 5)), (2, has(1, 9))]),
            Ok(0),
            "timeline first"
        );
        assert_eq!(choose(&[(1, has(1, 5)), (2, has(1, 5))]), Ok(1));
        assert!(choose(&[(0, has(1, 5)), (2, None)]).is_err());
        assert!(choose(&[(0, has(1, 5))]).is_err(), "two servers");
    }
}
