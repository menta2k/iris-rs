//! Raft network layer (task T010; research D1 open notes).
//!
//! Node-to-node append-entries / vote / install-snapshot RPC carried as JSON over
//! HTTP on the existing axum/reqwest stack. Every request is authenticated with
//! the shared-secret HMAC from [`super::transport`] (D7): the client stamps the
//! [`AUTH_HEADER`] tag of the body and the server rejects any request whose tag
//! does not verify, before touching the Raft core.
//!
//! * client side → [`NetworkClient`] + [`NetworkFactory`] implement openraft's
//!   [`RaftNetwork`] / [`RaftNetworkFactory`].
//! * server side → [`RaftRpcServer`] + [`router`] expose the three endpoints and
//!   forward verified requests to the local [`openraft::Raft`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use openraft::error::{
    InstallSnapshotError, NetworkError, RPCError, RaftError, RemoteError, Unreachable,
};
use openraft::network::{RPCOption, RaftNetwork, RaftNetworkFactory};
use openraft::raft::{
    AppendEntriesRequest, AppendEntriesResponse, InstallSnapshotRequest, InstallSnapshotResponse,
    VoteRequest, VoteResponse,
};
use openraft::BasicNode;

use super::transport::{Signer, AUTH_HEADER, NONCE_HEADER, TS_HEADER};
use super::type_config::{RaftNodeId, TypeConfig};

type NodeId = RaftNodeId;

const PATH_APPEND: &str = "/cluster/raft/append-entries";
const PATH_VOTE: &str = "/cluster/raft/vote";
const PATH_SNAPSHOT: &str = "/cluster/raft/install-snapshot";

/// A request whose timestamp is more than this many seconds from the server's
/// clock is rejected; a nonce is remembered for twice this long (security review
/// HIGH-1).
const CLOCK_SKEW_SECS: u64 = 30;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A process-unique nonce: wall-clock nanos plus a monotonic counter, so two
/// requests in the same nanosecond still differ. Replay detection only needs
/// uniqueness, not unpredictability (the server tracks seen values).
fn next_nonce() -> String {
    static CTR: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}-{n:x}")
}

/// Remembers recently-seen nonces so a captured-and-replayed request (within the
/// clock-skew window) is rejected even though its tag is valid.
#[derive(Default)]
struct ReplayGuard {
    seen: HashMap<String, u64>,
}

impl ReplayGuard {
    /// Record `nonce` at `now`; returns `false` if it was already seen inside the
    /// window (a replay). Prunes expired entries each call to stay bounded.
    fn observe(&mut self, nonce: &str, now: u64) -> bool {
        let window = CLOCK_SKEW_SECS * 2;
        self.seen
            .retain(|_, &mut t| now.saturating_sub(t) <= window);
        if self.seen.contains_key(nonce) {
            return false;
        }
        self.seen.insert(nonce.to_string(), now);
        true
    }
}

// ----------------------------- client side --------------------------------

/// An authenticated request to the node `to` (address, id).
pub(super) fn signed_post(
    client: &reqwest::Client,
    signer: &Signer,
    to: (&str, NodeId),
    path: &str,
    body: Vec<u8>,
) -> reqwest::RequestBuilder {
    let (base_url, target) = to;
    let ts = now_secs();
    let nonce = next_nonce();
    let tag = signer.sign_request(path, target, ts, &nonce, &body);
    client
        .post(format!("{}{path}", base_url.trim_end_matches('/')))
        .header(AUTH_HEADER, tag)
        .header(TS_HEADER, ts.to_string())
        .header(NONCE_HEADER, nonce)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(body)
}

/// Whether an answer without a signature is refused. Versions before 0.14 do not sign.
pub type Signed = Arc<dyn Fn() -> bool + Send + Sync>;

/// The path in the signature of an answer.
fn answer_path(path: &str) -> String {
    format!("{path}#answer")
}

/// A [`RaftNetwork`] to a single peer, created per target by [`NetworkFactory`].
pub struct NetworkClient {
    client: reqwest::Client,
    base_url: String,
    target: NodeId,
    signer: Signer,
    signed: Signed,
}

impl std::fmt::Debug for NetworkClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetworkClient")
            .field("target", &self.target)
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl NetworkClient {
    async fn send<Req, Resp, E>(
        &mut self,
        path: &str,
        req: &Req,
    ) -> Result<Resp, RPCError<NodeId, BasicNode, RaftError<NodeId, E>>>
    where
        Req: serde::Serialize,
        Resp: serde::de::DeserializeOwned,
        E: std::error::Error + serde::de::DeserializeOwned,
    {
        let body = serde_json::to_vec(req).map_err(|e| RPCError::Network(NetworkError::new(&e)))?;
        let to = (self.base_url.as_str(), self.target);
        let unreachable = |e: reqwest::Error| RPCError::Unreachable(Unreachable::new(&e));
        let request = signed_post(&self.client, &self.signer, to, path, body);
        let request = request.build().map_err(unreachable)?;
        let sent = request.headers().clone();
        let resp = self.client.execute(request).await.map_err(unreachable)?;
        let tag = resp.headers().get(AUTH_HEADER).cloned();

        let bytes = resp.bytes().await.map_err(unreachable)?;
        let genuine = match tag.as_ref().map(|t| t.to_str().unwrap_or_default()) {
            Some(tag) => {
                let path = answer_path(path);
                answer_is_from(&self.signer, self.target, &path, &sent, &bytes, tag)
            }
            None => !(self.signed)(),
        };
        if !genuine {
            let problem = std::io::Error::other("the answer is not from this node");
            return Err(RPCError::Network(NetworkError::new(&problem)));
        }

        // The server serializes `Result<Resp, RaftError>`: reconstruct it, mapping
        // a remote Raft error into `RemoteError`.
        let outcome: Result<Resp, RaftError<NodeId, E>> =
            serde_json::from_slice(&bytes).map_err(|e| RPCError::Network(NetworkError::new(&e)))?;
        outcome.map_err(|e| RPCError::RemoteError(RemoteError::new(self.target, e)))
    }
}

impl RaftNetwork<TypeConfig> for NetworkClient {
    async fn append_entries(
        &mut self,
        rpc: AppendEntriesRequest<TypeConfig>,
        _option: RPCOption,
    ) -> Result<AppendEntriesResponse<NodeId>, RPCError<NodeId, BasicNode, RaftError<NodeId>>> {
        self.send(PATH_APPEND, &rpc).await
    }

    async fn vote(
        &mut self,
        rpc: VoteRequest<NodeId>,
        _option: RPCOption,
    ) -> Result<VoteResponse<NodeId>, RPCError<NodeId, BasicNode, RaftError<NodeId>>> {
        self.send(PATH_VOTE, &rpc).await
    }

    async fn install_snapshot(
        &mut self,
        rpc: InstallSnapshotRequest<TypeConfig>,
        _option: RPCOption,
    ) -> Result<
        InstallSnapshotResponse<NodeId>,
        RPCError<NodeId, BasicNode, RaftError<NodeId, InstallSnapshotError>>,
    > {
        self.send(PATH_SNAPSHOT, &rpc).await
    }
}

/// Builds [`NetworkClient`]s for replication targets (openraft calls this once
/// per peer). It does not open a connection — reqwest connects lazily on use.
#[derive(Clone)]
pub struct NetworkFactory {
    client: reqwest::Client,
    signer: Signer,
    signed: Signed,
}

impl std::fmt::Debug for NetworkFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NetworkFactory")
    }
}

impl NetworkFactory {
    /// Create the factory with the shared signer.
    #[must_use]
    pub fn new(signer: Signer, signed: Signed) -> Self {
        Self {
            client: reqwest::Client::new(),
            signer,
            signed,
        }
    }
}

impl RaftNetworkFactory<TypeConfig> for NetworkFactory {
    type Network = NetworkClient;

    async fn new_client(&mut self, target: NodeId, node: &BasicNode) -> Self::Network {
        NetworkClient {
            client: self.client.clone(),
            base_url: node.addr.clone(),
            target,
            signer: self.signer.clone(),
            signed: self.signed.clone(),
        }
    }
}

// ----------------------------- server side --------------------------------

/// Checks that a request comes from a node of the cluster and is new.
pub(super) struct Guard {
    signer: Signer,
    /// This node's own id — bound into every verified request so a captured
    /// request cannot be replayed against a different node (security review
    /// HIGH-1 target binding).
    node_id: NodeId,
    replay: Mutex<ReplayGuard>,
}

impl Guard {
    pub(super) fn new(signer: Signer, node_id: NodeId) -> Self {
        Self {
            signer,
            node_id,
            replay: Mutex::new(ReplayGuard::default()),
        }
    }

    /// The tag of an answer to the request with `sent` headers.
    pub(super) fn sign_answer(&self, path: &str, sent: &HeaderMap, body: &[u8]) -> Option<String> {
        let (ts, nonce) = request_id(sent)?;
        Some(
            self.signer
                .sign_request(path, self.node_id, ts, nonce, body),
        )
    }
}

fn request_id(sent: &HeaderMap) -> Option<(u64, &str)> {
    let header = |name: &str| sent.get(name)?.to_str().ok();
    Some((header(TS_HEADER)?.parse().ok()?, header(NONCE_HEADER)?))
}

/// Whether the node `from` has given this answer to the request with `sent` headers.
pub(super) fn answer_is_from(
    signer: &Signer,
    from: NodeId,
    path: &str,
    sent: &HeaderMap,
    body: &[u8],
    tag: &str,
) -> bool {
    request_id(sent)
        .is_some_and(|(ts, nonce)| signer.verify_request(path, from, ts, nonce, body, tag))
}

/// Serves the three Raft RPC endpoints for the local node. Verifies the HMAC on
/// every request before forwarding it to the Raft core.
pub struct RaftRpcServer {
    raft: openraft::Raft<TypeConfig>,
    guard: Guard,
}

impl std::fmt::Debug for RaftRpcServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RaftRpcServer")
    }
}

impl RaftRpcServer {
    /// Wrap a running Raft instance and the shared signer.
    #[must_use]
    pub fn new(raft: openraft::Raft<TypeConfig>, signer: Signer, node_id: NodeId) -> Self {
        Self {
            raft,
            guard: Guard::new(signer, node_id),
        }
    }
}

/// The axum router exposing the node-to-node Raft RPC endpoints. Mount it on the
/// cluster bind listener (or the main server) alongside the app routes.
pub fn router(server: Arc<RaftRpcServer>) -> Router {
    // Explicit, bounded body limit so an unauthenticated peer cannot force an
    // arbitrary allocation before the HMAC is even checked (security review
    // HIGH-2). 16 MiB comfortably covers install-snapshot (the store holds only
    // small config state); append/vote are tiny.
    const MAX_RPC_BODY: usize = 16 * 1024 * 1024;
    Router::new()
        .route(PATH_APPEND, post(handle_append))
        .route(PATH_VOTE, post(handle_vote))
        .route(PATH_SNAPSHOT, post(handle_snapshot))
        .layer(DefaultBodyLimit::max(MAX_RPC_BODY))
        .with_state(server)
}

/// Verify the HMAC tag, returning the raw body on success.
pub(super) fn verify<'a>(
    server: &Guard,
    path: &str,
    headers: &HeaderMap,
    body: &'a Bytes,
) -> Result<&'a [u8], Response> {
    let unauth = || (StatusCode::UNAUTHORIZED, "invalid cluster auth").into_response();
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());

    let (Some(tag), Some(ts_raw), Some(nonce)) =
        (header(AUTH_HEADER), header(TS_HEADER), header(NONCE_HEADER))
    else {
        return Err(unauth());
    };
    let Ok(ts) = ts_raw.parse::<u64>() else {
        return Err(unauth());
    };

    // Reject a timestamp outside the skew window (bounds the replay horizon).
    let now = now_secs();
    if now.abs_diff(ts) > CLOCK_SKEW_SECS {
        return Err(unauth());
    }
    // Authenticate BEFORE touching the replay cache, so an unauthenticated peer
    // cannot pollute it.
    if !server
        .signer
        .verify_request(path, server.node_id, ts, nonce, body, tag)
    {
        return Err(unauth());
    }
    // Reject a replayed (already-seen) nonce within the window.
    let fresh = server
        .replay
        .lock()
        .map(|mut g| g.observe(nonce, now))
        .unwrap_or(false);
    if !fresh {
        return Err(unauth());
    }
    Ok(body)
}

/// A malformed body from an already-authenticated peer: log the serde detail
/// locally for the operator, but return only a generic status to the wire so the
/// parser internals are not echoed back (security review LOW-3).
pub(super) fn decode_err(path: &str, e: &serde_json::Error) -> Response {
    tracing::warn!(target: "iris_cluster::raft", %path, error = %e, "rejected malformed Raft RPC body");
    (StatusCode::BAD_REQUEST, "malformed request body").into_response()
}

/// Serialize a `Result<Resp, RaftError>` outcome to a JSON response.
fn json_outcome<Resp, E>(
    guard: &Guard,
    path: &str,
    sent: &HeaderMap,
    outcome: Result<Resp, RaftError<NodeId, E>>,
) -> Response
where
    Resp: serde::Serialize,
    E: std::error::Error + serde::Serialize,
{
    match serde_json::to_vec(&outcome) {
        Ok(bytes) => match guard.sign_answer(&answer_path(path), sent, &bytes) {
            Some(tag) => {
                let json = "application/json".to_string();
                let headers = [
                    (axum::http::header::CONTENT_TYPE.as_str(), json),
                    (AUTH_HEADER, tag),
                ];
                (StatusCode::OK, headers, bytes).into_response()
            }
            None => StatusCode::BAD_REQUEST.into_response(),
        },
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("encode response: {e}"),
        )
            .into_response(),
    }
}

async fn handle_append(
    State(server): State<Arc<RaftRpcServer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let bytes = match verify(&server.guard, PATH_APPEND, &headers, &body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let req: AppendEntriesRequest<TypeConfig> = match serde_json::from_slice(bytes) {
        Ok(r) => r,
        Err(e) => return decode_err(PATH_APPEND, &e),
    };
    let outcome = server.raft.append_entries(req).await;
    json_outcome(&server.guard, PATH_APPEND, &headers, outcome)
}

async fn handle_vote(
    State(server): State<Arc<RaftRpcServer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let bytes = match verify(&server.guard, PATH_VOTE, &headers, &body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let req: VoteRequest<NodeId> = match serde_json::from_slice(bytes) {
        Ok(r) => r,
        Err(e) => return decode_err(PATH_VOTE, &e),
    };
    let outcome = server.raft.vote(req).await;
    json_outcome(&server.guard, PATH_VOTE, &headers, outcome)
}

async fn handle_snapshot(
    State(server): State<Arc<RaftRpcServer>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let bytes = match verify(&server.guard, PATH_SNAPSHOT, &headers, &body) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let req: InstallSnapshotRequest<TypeConfig> = match serde_json::from_slice(bytes) {
        Ok(r) => r,
        Err(e) => return decode_err(PATH_SNAPSHOT, &e),
    };
    let outcome = server.raft.install_snapshot(req).await;
    json_outcome(&server.guard, PATH_SNAPSHOT, &headers, outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    /// Gives its vote to everybody, with the tag that `tag` makes.
    async fn vote_from(tag: fn(&Guard, &HeaderMap, &[u8]) -> Option<String>, signed: bool) -> bool {
        let guard = Arc::new(Guard::new(Signer::new(SECRET).unwrap(), 2));
        let answer = move |headers: HeaderMap| async move {
            let vote = VoteResponse::<NodeId> {
                vote: openraft::Vote::new(9, 1),
                vote_granted: true,
                last_log_id: None,
            };
            let body = serde_json::to_vec(&Ok::<_, RaftError<NodeId>>(vote)).unwrap();
            let tag = tag(&guard, &headers, &body);
            let tag = tag.map(|t| (AUTH_HEADER, t));
            (axum::response::AppendHeaders(tag), body)
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().route(PATH_VOTE, post(answer));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let mut factory =
            NetworkFactory::new(Signer::new(SECRET).unwrap(), Arc::new(move || signed));
        let mut client = factory.new_client(2, &BasicNode { addr }).await;
        let request = VoteRequest::new(openraft::Vote::new(9, 1), None);
        let option = RPCOption::new(std::time::Duration::from_secs(5));
        let accepted = client.vote(request, option).await.is_ok();
        server.abort();
        accepted
    }

    #[tokio::test]
    async fn an_answer_must_come_from_the_node_that_was_asked() {
        let genuine =
            |g: &Guard, h: &HeaderMap, b: &[u8]| g.sign_answer(&answer_path(PATH_VOTE), h, b);
        assert!(vote_from(genuine, true).await);
        assert!(vote_from(genuine, false).await);
        let changed = |g: &Guard, h: &HeaderMap, _: &[u8]| {
            g.sign_answer(&answer_path(PATH_VOTE), h, b"another answer")
        };
        assert!(!vote_from(changed, false).await);
        let other_path = |g: &Guard, h: &HeaderMap, b: &[u8]| g.sign_answer(PATH_VOTE, h, b);
        assert!(!vote_from(other_path, false).await);
        // An older version does not sign.
        let none = |_: &Guard, _: &HeaderMap, _: &[u8]| None;
        assert!(vote_from(none, false).await);
        assert!(!vote_from(none, true).await);
    }
}
