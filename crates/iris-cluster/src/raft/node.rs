//! The openraft-backed cluster node (ties together T009/T010/T011; wired by T016).
//!
//! [`RaftNode::start`] opens the redb store, builds the authenticated network, and
//! spawns an [`openraft::Raft`] for this node. [`RaftNode::rpc_router`] yields the
//! axum router of inter-node endpoints to mount on the cluster bind listener.
//! [`RaftNode::leadership`] hands back an `Arc<dyn Leadership>` (a
//! [`RaftLeadership`]) that reports leader/term/quorum from live Raft metrics —
//! the same trait the single-node [`crate::PermanentLeader`] implements.
//!
//! Running the election loop with tuned timeouts and gating the apply path are
//! later tasks (T032/T033); this module only makes the node run and expose
//! [`Leadership`].

use std::collections::BTreeMap;
use std::sync::Arc;

use openraft::{BasicNode, Config, Raft};

use iris_config::ClusterConfig;
use iris_core::DomainError;

use super::database::NodePeers;
use super::decisions::{stand_back, Ask, Asked, Desk, Told};
use super::rpc::{router, Guard, NetworkFactory, RaftRpcServer};
use super::store::RedbStore;
use super::transport::Signer;
use super::type_config::{ClusterRequest, RaftNodeId, TypeConfig};

pub(super) use super::type_config::node_key;
use crate::database::Timelines;
use crate::state::{Leadership, LeadershipState, NodeId, Role, Term};
use crate::switch::{Change, DatabaseDecisions, Decisions};

/// An entry that takes longer may still be stored, see [`DatabaseDecisions::sure`].
const WRITTEN_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// A member of the cluster: its stable name and reachable RPC base URL.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub(super) name: String,
    pub(super) addr: String,
}

/// Running openraft node for this process.
#[derive(Clone)]
pub struct RaftNode {
    raft: Raft<TypeConfig>,
    signer: Signer,
    /// u64 id → member (self + peers), for id↔name mapping and initialization.
    members: Arc<BTreeMap<RaftNodeId, Member>>,
    this_name: String,
    store: RedbStore,
    timelines: Arc<Timelines>,
    /// For the other nodes, with this one left out.
    peers: Arc<NodePeers>,
    /// Whether somebody has asked for a planned switch.
    asked: Asked,
}

impl std::fmt::Debug for RaftNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RaftNode")
            .field("this", &self.this_name)
            .field("members", &self.members.len())
            .finish_non_exhaustive()
    }
}

/// Normalize a configured address into an RPC base URL (default scheme http).
fn base_url(addr: &str) -> String {
    let a = addr.trim();
    if a.contains("://") {
        a.to_string()
    } else {
        format!("http://{a}")
    }
}

/// Parse `cluster.peers` (`name@addr`) plus this node into the member map.
/// If this node's id is absent from `peers`, it is added using `bind`'s address.
pub(super) fn build_members(
    cfg: &ClusterConfig,
) -> Result<(RaftNodeId, String, BTreeMap<RaftNodeId, Member>), DomainError> {
    let this_name = cfg.node_id.trim().to_string();
    if this_name.is_empty() {
        return Err(DomainError::validation(
            "cluster.node_id is required for the Raft node",
        ));
    }
    let mut members = BTreeMap::new();
    for peer in &cfg.peers {
        let (name, addr) = peer.split_once('@').ok_or_else(|| {
            DomainError::validation(format!("cluster peer '{peer}' must be 'node_id@host:port'"))
        })?;
        let name = name.trim();
        let addr = addr.trim();
        if name.is_empty() || addr.is_empty() {
            return Err(DomainError::validation(format!(
                "cluster peer '{peer}' has an empty id or address"
            )));
        }
        members.insert(
            node_key(name),
            Member {
                name: name.to_string(),
                addr: base_url(addr),
            },
        );
    }
    let this_id = node_key(&this_name);
    members.entry(this_id).or_insert_with(|| Member {
        name: this_name.clone(),
        addr: base_url(&cfg.bind),
    });
    Ok((this_id, this_name, members))
}

impl RaftNode {
    /// Open the store, build the authenticated network, and spawn the Raft task.
    ///
    /// # Errors
    /// Returns a dependency/validation error if config is invalid or the embedded
    /// store cannot be opened, or a Raft startup failure.
    pub async fn start(cfg: &ClusterConfig) -> Result<Self, DomainError> {
        let signer = Signer::new(&cfg.secret)?;
        let (this_id, this_name, members) = build_members(cfg)?;

        let timelines = Arc::new(Timelines::open(&cfg.resolved_data_dir())?);
        let store = RedbStore::open(cfg.resolved_data_dir().join("raft.redb"))?;

        // Election/heartbeat tuned well under the 60s failover target (SC-004);
        // final tuning is T032's concern.
        let raft_config = Config {
            cluster_name: "iris-cluster".to_string(),
            heartbeat_interval: 500,
            election_timeout_min: 1500,
            election_timeout_max: 3000,
            ..Default::default()
        }
        .validate()
        .map_err(|e| DomainError::validation(format!("invalid raft config: {e}")))?;

        let network = {
            let store = store.clone();
            // With decisions in the log, all nodes have a version that signs its answers.
            let signed = move || store.decisions().map_or(true, |d| d.entry > 0);
            NetworkFactory::new(signer.clone(), Arc::new(signed))
        };

        let raft = Raft::new(
            this_id,
            Arc::new(raft_config),
            network,
            store.clone(),
            store.clone(),
        )
        .await
        .map_err(|e| DomainError::dependency(format!("raft startup failed: {e}")))?;

        // Observe leadership changes (US3 T036 / observability): emit a
        // structured log on every leader or term transition. Detached task,
        // lives for the process; stops when the metrics channel closes.
        {
            let mut rx = raft.metrics();
            let name = this_name.clone();
            tokio::spawn(async move {
                let mut last: (Option<RaftNodeId>, u64) = (None, 0);
                loop {
                    let (leader, term, state) = {
                        let m = rx.borrow_and_update();
                        (m.current_leader, m.current_term, m.state)
                    };
                    if (leader, term) != last {
                        tracing::info!(
                            node = %name, term, ?leader, ?state,
                            "cluster leadership changed"
                        );
                        last = (leader, term);
                    }
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            });
        }

        Ok(Self {
            raft,
            signer,
            members: Arc::new(members),
            this_name,
            store,
            timelines,
            peers: Arc::new(NodePeers::new(cfg)?),
            asked: Asked::default(),
        })
    }

    /// The timelines of the database that this node knows (spec 032).
    #[must_use]
    pub fn timelines(&self) -> Arc<Timelines> {
        self.timelines.clone()
    }

    /// The decisions about the database (spec 033).
    #[must_use]
    pub fn decisions(&self) -> Arc<dyn DatabaseDecisions> {
        Arc::new(self.clone())
    }

    /// The axum router of node-to-node Raft RPC endpoints (HMAC-authenticated).
    pub fn rpc_router(&self) -> axum::Router {
        let server = Arc::new(RaftRpcServer::new(
            self.raft.clone(),
            self.signer.clone(),
            node_key(&self.this_name),
        ));
        let guard = Guard::new(self.signer.clone(), node_key(&self.this_name));
        let desk = Desk {
            raft: self.raft.clone(),
            decisions: self.decisions(),
            asked: self.asked.clone(),
        };
        let guard_of_desk = Guard::new(self.signer.clone(), node_key(&self.this_name));
        router(server)
            .merge(super::database::router(guard, self.timelines.clone()))
            .merge(super::decisions::router(guard_of_desk, desk))
    }

    /// Lets the node `to` become the leader instead of this one. Nobody leads for some seconds.
    ///
    /// # Errors
    /// Returns an error, before anything changes, if this node does not lead or `to` does not
    /// answer.
    pub async fn hand_over_to(&self, to: &str) -> Result<(), DomainError> {
        if !self.leadership().is_leader() {
            return Err(DomainError::conflict("this node is not the leader"));
        }
        let others = self.members.values().map(|m| m.name.as_str());
        for other in others.filter(|n| *n != to && *n != self.this_name) {
            // One that does not answer cannot win anyway.
            self.peers.ask_one(other, &Ask::Wait).await;
        }
        if !matches!(
            self.peers.ask_one(to, &Ask::Lead).await,
            Some(Told::Decisions(_))
        ) {
            return Err(DomainError::dependency(format!("{to} does not answer")));
        }
        stand_back(&self.raft);
        Ok(())
    }

    /// Initialize the cluster membership if this node has not yet been
    /// initialized. Idempotent: a no-op once the cluster is formed. Call on the
    /// bootstrap node (or every node — only the first to win takes effect).
    ///
    /// # Errors
    /// Returns a dependency error if the Raft core cannot be queried/initialized
    /// for a reason other than "already initialized".
    pub async fn initialize(&self) -> Result<(), DomainError> {
        let initialized = self
            .raft
            .is_initialized()
            .await
            .map_err(|e| DomainError::dependency(format!("raft is_initialized: {e}")))?;
        if initialized {
            return Ok(());
        }
        let nodes: BTreeMap<RaftNodeId, BasicNode> = self
            .members
            .iter()
            .map(|(id, m)| (*id, BasicNode::new(m.addr.clone())))
            .collect();
        match self.raft.initialize(nodes).await {
            Ok(()) => Ok(()),
            // A concurrent/earlier initialize is fine — the cluster is formed.
            Err(e) if format!("{e}").contains("already") => Ok(()),
            Err(e) => Err(DomainError::dependency(format!("raft initialize: {e}"))),
        }
    }

    /// A shared [`Leadership`] handle backed by live Raft metrics.
    #[must_use]
    pub fn leadership(&self) -> Arc<dyn Leadership> {
        Arc::new(RaftLeadership {
            raft: self.raft.clone(),
            members: self.members.clone(),
            this_name: self.this_name.clone(),
        })
    }

    /// Gracefully stop the Raft core task (releases the embedded store lock).
    ///
    /// # Errors
    /// Returns a dependency error if the Raft core task panicked on shutdown.
    pub async fn shutdown(&self) -> Result<(), DomainError> {
        self.raft
            .shutdown()
            .await
            .map_err(|e| DomainError::dependency(format!("raft shutdown: {e}")))
    }

    /// The underlying Raft handle (for later tasks: apply/membership).
    #[must_use]
    pub fn raft(&self) -> &Raft<TypeConfig> {
        &self.raft
    }

    /// The embedded store (diagnostics).
    #[must_use]
    pub fn store(&self) -> &RedbStore {
        &self.store
    }
}

#[async_trait::async_trait]
impl DatabaseDecisions for RaftNode {
    fn now(&self) -> Result<Decisions, DomainError> {
        self.store.decisions()
    }

    async fn add(&self, change: Change) -> Result<bool, DomainError> {
        let entry = ClusterRequest::Database(change);
        let written = tokio::time::timeout(WRITTEN_WITHIN, self.raft.client_write(entry)).await;
        let written = written
            .map_err(|_| DomainError::dependency("fewer than half of the nodes answer"))?
            .map_err(|e| DomainError::dependency(format!("the log of the cluster: {e}")))?;
        Ok(!written.data.refused)
    }

    async fn hand_over(&self, to: &str) -> Result<(), DomainError> {
        self.hand_over_to(to).await
    }

    fn asked(&self) -> bool {
        self.asked.take()
    }
}

/// [`Leadership`] implementation reading openraft metrics (task T016 + the
/// "RaftLeadership" struct): current leader, term, role and quorum.
#[derive(Clone)]
pub struct RaftLeadership {
    raft: Raft<TypeConfig>,
    members: Arc<BTreeMap<RaftNodeId, Member>>,
    this_name: String,
}

impl std::fmt::Debug for RaftLeadership {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RaftLeadership")
            .field("this", &self.this_name)
            .finish_non_exhaustive()
    }
}

impl RaftLeadership {
    fn name_of(&self, id: RaftNodeId) -> NodeId {
        self.members.get(&id).map_or_else(
            || NodeId::new(id.to_string()),
            |m| NodeId::new(m.name.clone()),
        )
    }
}

impl Leadership for RaftLeadership {
    fn state(&self) -> LeadershipState {
        let m = self.raft.metrics().borrow().clone();
        let role = match m.state {
            openraft::ServerState::Leader => Role::Leader,
            openraft::ServerState::Learner => Role::Learner,
            // Candidate / Follower / Shutdown all mean "not leading here".
            _ => Role::Follower,
        };
        let leader_id = m.current_leader.map(|id| self.name_of(id));
        // Quorum = the cluster currently has a leader. openraft only reports a
        // current_leader while a majority is reachable (it steps a leader down
        // once it can't reach quorum), so this is true on every node of a healthy
        // cluster — including followers — and false during an election or on the
        // minority side of a partition. `is_leader()` additionally requires
        // role==Leader, and the epoch CAS in `apply_guard` is the authoritative
        // fence on top, so widening quorum here does not weaken the apply gate.
        let has_quorum = m.current_leader.is_some();
        LeadershipState {
            node_id: NodeId::new(self.this_name.clone()),
            role,
            term: Term::new(m.current_term),
            leader_id,
            has_quorum,
        }
    }

    fn cluster_overview(&self) -> crate::ClusterOverview {
        let m = self.raft.metrics().borrow().clone();
        let leader_raw = m.current_leader;
        let is_leader_here = m.state == openraft::ServerState::Leader;
        let repl = m.replication.as_ref();
        let membership = m.membership_config.membership();
        let voters: std::collections::BTreeSet<RaftNodeId> = membership.voter_ids().collect();

        let mut members = Vec::new();
        for (id, _node) in membership.nodes() {
            let id = *id;
            let name = self.name_of(id);
            let is_self = name.as_str() == self.this_name.as_str();
            // Reachability: the leader tracks a replication stream to each
            // follower; a follower only knows it can reach the current leader.
            let reachable = if is_self {
                Some(true)
            } else if is_leader_here {
                Some(repl.is_some_and(|r| r.contains_key(&id)))
            } else if Some(id) == leader_raw {
                Some(true)
            } else {
                None
            };
            members.push(crate::MemberHealth {
                node_id: name,
                is_voter: voters.contains(&id),
                is_leader: Some(id) == leader_raw,
                reachable,
            });
        }

        crate::ClusterOverview {
            term: Term::new(m.current_term),
            leader_id: leader_raw.map(|id| self.name_of(id)),
            has_quorum: leader_raw.is_some(),
            members,
        }
    }
}
