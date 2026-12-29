//! What nodes and commands ask each other about the automatic switch (spec 033). Signed in the
//! same way as the log itself: who has the secret of the cluster can do both.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use iris_core::DomainError;
use openraft::Raft;
use serde::{Deserialize, Serialize};

use super::database::NodePeers;
use super::rpc::{decode_err, verify, Guard};
use super::transport::AUTH_HEADER;
use super::type_config::TypeConfig;
use crate::switch::{Change, DatabaseDecisions, Decisions};

const PATH: &str = "/cluster/decisions";
const ANSWER: &str = "/cluster/decisions#answer";
const MAX_BODY: usize = 4096;
/// The leader looks each second, and one look takes some seconds if a server does not answer.
const ASKED_FOR: Duration = Duration::from_secs(15);
/// Longer than an entry may take.
const ANSWERS_WITHIN: Duration = Duration::from_secs(8);
/// The other nodes refuse a new leader for so long after the last sign of the old one.
const LEASE: Duration = Duration::from_millis(3_300);
/// Then everything goes on as before, also if no node has become the leader.
const HANDED_OVER_WITHIN: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ask {
    Decisions,
    /// Only the leader can.
    Add(Change),
    /// A planned switch, which the leader begins soon.
    Switch,
    /// To become the leader.
    Lead,
    /// Not to become the leader for some seconds.
    Wait,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Told {
    Decisions(Decisions),
    /// Another node is the leader.
    NotLeader,
    /// Another decision came first.
    Refused,
    Failed(String),
}

/// What a running node offers to the others.
#[derive(Clone)]
pub(super) struct Desk {
    pub(super) raft: Raft<TypeConfig>,
    pub(super) decisions: Arc<dyn DatabaseDecisions>,
    pub(super) asked: Asked,
}

/// A request for a planned switch. An old one does not count: nobody expects it any more.
#[derive(Debug, Clone, Default)]
pub(super) struct Asked(Arc<Mutex<Option<Instant>>>);

impl Asked {
    fn set(&self) {
        if let Ok(mut at) = self.0.lock() {
            *at = Some(Instant::now());
        }
    }

    pub(super) fn take(&self) -> bool {
        let at = self.0.lock().ok().and_then(|mut at| at.take());
        at.is_some_and(|at| at.elapsed() < ASKED_FOR)
    }
}

impl Desk {
    fn leads(&self) -> bool {
        self.raft.metrics().borrow().state == openraft::ServerState::Leader
    }

    fn now(&self) -> Told {
        match self.decisions.now() {
            Ok(now) => Told::Decisions(now),
            Err(e) => Told::Failed(e.message),
        }
    }

    async fn answer(&self, ask: Ask) -> Told {
        match ask {
            Ask::Decisions => self.now(),
            Ask::Add(_) | Ask::Switch if !self.leads() => Told::NotLeader,
            Ask::Add(change) => match self.decisions.add(change).await {
                Ok(true) => self.now(),
                Ok(false) => Told::Refused,
                Err(e) => Told::Failed(e.message),
            },
            Ask::Switch => {
                self.asked.set();
                self.now()
            }
            Ask::Lead => {
                let raft = self.raft.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(LEASE).await;
                    if let Err(e) = raft.trigger().elect().await {
                        tracing::warn!("this node could not become the leader: {e}");
                    }
                });
                self.now()
            }
            Ask::Wait => {
                stand_back(&self.raft);
                self.now()
            }
        }
    }
}

/// This node does not become or stay the leader for some seconds.
pub(super) fn stand_back(raft: &Raft<TypeConfig>) {
    let raft = raft.clone();
    raft.runtime_config().elect(false);
    raft.runtime_config().heartbeat(false);
    tokio::spawn(async move {
        tokio::time::sleep(HANDED_OVER_WITHIN).await;
        raft.runtime_config().elect(true);
        raft.runtime_config().heartbeat(true);
    });
}

type Shared = Arc<(Guard, Desk)>;

pub(super) fn router(guard: Guard, desk: Desk) -> Router {
    Router::new()
        .route(PATH, post(handle))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(Arc::new((guard, desk)))
}

async fn handle(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let (guard, desk) = &*shared;
    let bytes = match verify(guard, PATH, &headers, &body) {
        Ok(b) => b,
        Err(refused) => return refused,
    };
    let ask: Ask = match serde_json::from_slice(bytes) {
        Ok(a) => a,
        Err(e) => return decode_err(PATH, &e),
    };
    let body = serde_json::to_vec(&desk.answer(ask).await).unwrap_or_default();
    match guard.sign_answer(ANSWER, &headers, &body) {
        Some(tag) => ([(AUTH_HEADER, tag)], body).into_response(),
        None => StatusCode::BAD_REQUEST.into_response(),
    }
}

impl NodePeers {
    /// The answer of each node.
    pub async fn ask(&self, ask: &Ask) -> Vec<(String, Option<Told>)> {
        let body = serde_json::to_vec(ask).unwrap_or_default();
        self.ask_all(PATH, ANSWER, &body, ANSWERS_WITHIN).await
    }

    pub(super) async fn ask_one(&self, name: &str, ask: &Ask) -> Option<Told> {
        let body = serde_json::to_vec(ask).unwrap_or_default();
        self.ask_named(name, PATH, ANSWER, body, ANSWERS_WITHIN)
            .await
    }

    /// Asks the leader, whichever node that is.
    ///
    /// # Errors
    /// Returns an error if there is no leader, or if it refuses.
    pub async fn ask_leader(&self, ask: &Ask) -> Result<Decisions, DomainError> {
        for (name, told) in self.ask(ask).await {
            match told {
                Some(Told::Decisions(now)) => return Ok(now),
                Some(Told::Refused) => {
                    return Err(DomainError::conflict(
                        "another decision about the database is not complete yet",
                    ))
                }
                Some(Told::Failed(e)) => {
                    return Err(DomainError::dependency(format!("{name}: {e}")));
                }
                Some(Told::NotLeader) | None => {}
            }
        }
        Err(DomainError::dependency(
            "no node leads the cluster: more than half of the Iris nodes must run",
        ))
    }

    /// The newest decisions that any node knows. `None` if fewer than half of the nodes answer:
    /// then there may be a newer one.
    pub async fn newest(&self) -> Option<Decisions> {
        let told = self.ask(&Ask::Decisions).await;
        let nodes = told.len();
        let known: Vec<Decisions> = told
            .into_iter()
            .filter_map(|(_, t)| match t {
                Some(Told::Decisions(d)) => Some(d),
                _ => None,
            })
            .collect();
        if known.len() * 2 <= nodes {
            return None;
        }
        known
            .into_iter()
            .max_by_key(|d| (d.number, d.done, d.entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_counts_once_and_not_for_long() {
        let asked = Asked::default();
        assert!(!asked.take());
        asked.set();
        assert!(asked.take());
        assert!(!asked.take());
        *asked.0.lock().unwrap() = Instant::now().checked_sub(ASKED_FOR);
        assert!(!asked.take());
    }
}
