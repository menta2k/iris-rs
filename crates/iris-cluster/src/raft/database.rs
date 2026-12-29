//! The nodes tell each other the newest timeline of the database (spec 032), over the same
//! authenticated channel as Raft. Not through Raft: it must also work without a leader.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use iris_config::ClusterConfig;
use iris_core::DomainError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::node::{build_members, node_key};
use super::rpc::{answer_is_from, decode_err, signed_post, verify, Guard};
use super::transport::{Signer, AUTH_HEADER};
use crate::database::{DatabasePeers, Known, PeerAnswer, Timelines};

const PATH: &str = "/cluster/database";
/// For the authentication of an answer, so that a request cannot pass for one.
const ANSWER: &str = "/cluster/database#answer";
const MAX_BODY: usize = 4096;
const ANSWERS_WITHIN: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize)]
struct Seen {
    system: String,
    timeline: i32,
}

type Shared = Arc<(Guard, Arc<Timelines>)>;

pub(super) fn router(guard: Guard, timelines: Arc<Timelines>) -> Router {
    Router::new()
        .route(PATH, post(handle))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(Arc::new((guard, timelines)))
}

async fn handle(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    let (guard, timelines) = &*shared;
    let bytes = match verify(guard, PATH, &headers, &body) {
        Ok(b) => b,
        Err(refused) => return refused,
    };
    let seen: Seen = match serde_json::from_slice(bytes) {
        Ok(s) => s,
        Err(e) => return decode_err(PATH, &e),
    };
    let known = Known {
        timeline: seen.timeline,
        decided: false,
    };
    match timelines.learn(&seen.system, known) {
        Ok(known) => {
            let answer = PeerAnswer {
                timeline: known.timeline,
                reaches: timelines.seen(),
                switches: true,
                helper: std::path::Path::new(crate::switch::REPAIR_SOCKET).exists(),
            };
            let body = serde_json::to_vec(&answer).unwrap_or_default();
            match guard.sign_answer(ANSWER, &headers, &body) {
                Some(tag) => ([(AUTH_HEADER, tag)], body).into_response(),
                None => StatusCode::BAD_REQUEST.into_response(),
            }
        }
        Err(e) => {
            tracing::error!("the timeline of the database: {}", e.message);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

struct Peer {
    name: String,
    url: String,
}

/// The other nodes of the cluster.
pub struct NodePeers {
    client: reqwest::Client,
    signer: Signer,
    peers: Vec<Peer>,
}

impl std::fmt::Debug for NodePeers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NodePeers({})", self.peers.len())
    }
}

impl NodePeers {
    /// # Errors
    /// Returns an error if the configuration of the cluster is not valid.
    pub fn new(cfg: &ClusterConfig) -> Result<Self, DomainError> {
        let (this, _, members) = build_members(cfg)?;
        let others = members.into_iter().filter(|(id, _)| *id != this);
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(ANSWERS_WITHIN)
                .build()
                .map_err(|e| DomainError::internal(format!("http client: {e}")))?,
            signer: Signer::new(&cfg.secret)?,
            peers: others
                .map(|(_, m)| Peer {
                    name: m.name,
                    url: m.addr,
                })
                .collect(),
        })
    }

    /// With this node: for commands, which run beside it.
    ///
    /// # Errors
    /// Returns an error if the configuration of the cluster is not valid.
    pub fn all(cfg: &ClusterConfig) -> Result<Self, DomainError> {
        let (_, _, members) = build_members(cfg)?;
        let peers = members.into_values().map(|m| Peer {
            name: m.name,
            url: m.addr,
        });
        Ok(Self {
            peers: peers.collect(),
            ..Self::new(cfg)?
        })
    }

    fn ask_peer<T: DeserializeOwned + Send + 'static>(
        &self,
        peer: &Peer,
        paths: (&'static str, &'static str),
        body: Vec<u8>,
        within: Duration,
    ) -> tokio::task::JoinHandle<Option<T>> {
        let to = (peer.url.as_str(), node_key(&peer.name));
        let (path, answer_path) = paths;
        let request = signed_post(&self.client, &self.signer, to, path, body).timeout(within);
        let (client, signer, id) = (self.client.clone(), self.signer.clone(), to.1);
        tokio::spawn(async move {
            let request = request.build().ok()?;
            // They make the answer valid for this request only.
            let sent = request.headers().clone();
            let answer = client.execute(request).await.ok()?;
            let answer = answer.error_for_status().ok()?;
            let tag = answer
                .headers()
                .get(AUTH_HEADER)?
                .to_str()
                .ok()?
                .to_string();
            let body = answer.bytes().await.ok()?;
            if !answer_is_from(&signer, id, answer_path, &sent, &body, &tag) {
                tracing::warn!("an answer about the database is not from a node of the cluster");
                return None;
            }
            serde_json::from_slice(&body).ok()
        })
    }

    pub(super) async fn ask_all<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &'static str,
        answer: &'static str,
        body: &[u8],
        within: Duration,
    ) -> Vec<(String, Option<T>)> {
        let ask = |p: &Peer| {
            let asked = self.ask_peer(p, (path, answer), body.to_vec(), within);
            (p.name.clone(), asked)
        };
        let asked: Vec<_> = self.peers.iter().map(ask).collect();
        let mut answers = Vec::with_capacity(asked.len());
        for (name, answer) in asked {
            answers.push((name, answer.await.ok().flatten()));
        }
        answers
    }

    pub(super) async fn ask_named<T: DeserializeOwned + Send + 'static>(
        &self,
        name: &str,
        path: &'static str,
        answer: &'static str,
        body: Vec<u8>,
        within: Duration,
    ) -> Option<T> {
        let peer = self.peers.iter().find(|p| p.name == name)?;
        let asked = self.ask_peer(peer, (path, answer), body, within);
        asked.await.ok().flatten()
    }
}

#[async_trait]
impl DatabasePeers for NodePeers {
    async fn tell(&self, system: &str, timeline: i32) -> Vec<(String, Option<PeerAnswer>)> {
        let seen = Seen {
            system: system.into(),
            timeline,
        };
        let body = serde_json::to_vec(&seen).unwrap_or_default();
        self.ask_all(PATH, ANSWER, &body, ANSWERS_WITHIN).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    async fn node(name: &str) -> (String, Arc<Timelines>) {
        let dir = std::env::temp_dir().join(format!("iris-peers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let timelines = Arc::new(Timelines::open(&dir).unwrap());
        let guard = Guard::new(Signer::new(SECRET).unwrap(), node_key(name));
        let app = router(guard, timelines.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let peer = format!("{name}@{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        (peer, timelines)
    }

    fn peers(secret: &str, others: &[&str]) -> NodePeers {
        let cfg = ClusterConfig {
            node_id: "a".into(),
            bind: "127.0.0.1:1".into(),
            secret: secret.into(),
            peers: others.iter().map(ToString::to_string).collect(),
            ..Default::default()
        };
        NodePeers::new(&cfg).unwrap()
    }

    #[tokio::test]
    async fn nodes_tell_each_other_the_highest() {
        let (b, at_b) = node("b").await;
        let gone = "c@127.0.0.1:9";
        let a = peers(SECRET, &[&b, gone]);
        let of_b = |answers: Vec<(String, Option<PeerAnswer>)>| {
            assert_eq!(answers.len(), 2);
            assert!(answers.iter().any(|(n, a)| n == "c" && a.is_none()));
            answers.into_iter().find(|(n, _)| n == "b").unwrap().1
        };
        let first = of_b(a.tell("7", 2).await).unwrap();
        assert_eq!((first.timeline, first.reaches), (2, None));
        at_b.set_seen(Some(3));
        at_b.learn(
            "7",
            Known {
                timeline: 3,
                decided: true,
            },
        )
        .unwrap();
        let second = of_b(a.tell("7", 2).await).unwrap();
        assert_eq!((second.timeline, second.reaches), (3, Some(3)));
        // Only asking changes nothing.
        assert_eq!(of_b(a.tell("8", 0).await).unwrap().timeline, 0);
    }

    #[tokio::test]
    async fn a_forged_or_repeated_answer_is_none() {
        let (b, _) = node("e").await;
        let real = format!("http://{}{PATH}", b.split_once('@').unwrap().1);
        // Between the nodes: repeats the first answer of the real node, with its tag.
        let first: Arc<tokio::sync::OnceCell<(String, Bytes)>> = Arc::default();
        let app = Router::new().route(
            PATH,
            post(move |headers: HeaderMap, body: Bytes| async move {
                let load = || async {
                    let request = reqwest::Client::new().post(real).headers(headers);
                    let answer = request.body(body).send().await.unwrap();
                    let tag = answer.headers()[AUTH_HEADER].to_str().unwrap().to_string();
                    (tag, answer.bytes().await.unwrap())
                };
                let (tag, body) = first.get_or_init(load).await.clone();
                ([(AUTH_HEADER, tag)], body)
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let between = format!("e@{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let a = peers(SECRET, &[&between]);
        assert!(a.tell("7", 2).await[0].1.is_some());
        assert_eq!(a.tell("7", 2).await[0].1, None, "repeated");
    }

    #[tokio::test]
    async fn a_stranger_gets_no_answer_and_changes_nothing() {
        let (b, at_b) = node("d").await;
        let stranger = peers("another secret of the same length!", &[&b]);
        assert_eq!(stranger.tell("7", 9).await[0].1, None);
        assert_eq!(at_b.learn("7", Known::default()).unwrap().timeline, 0);
    }
}
