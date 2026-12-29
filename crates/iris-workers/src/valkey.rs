//! Runs on every node (spec 034): looks at the Valkey cluster, for the page and Self Test. The
//! leader also moves a main instance back to a server that was away.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iris_cluster::Leadership;
use iris_core::valkey_state::ValkeyState;
use iris_core::DomainResult;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::Job;

const EVERY: Duration = Duration::from_secs(10);
/// A server that has just come back may go away again.
const STEADY_FOR: Duration = Duration::from_secs(60);
const NEXT_ATTEMPT_AFTER: Duration = Duration::from_secs(300);

#[async_trait]
pub trait ValkeyCluster: Send + Sync {
    async fn state(&self) -> DomainResult<ValkeyState>;
    async fn make_main(&self, address: &str) -> DomainResult<()>;
}

/// The real one: the addresses with their password.
struct Seeds(Vec<String>);

#[async_trait]
impl ValkeyCluster for Seeds {
    async fn state(&self) -> DomainResult<ValkeyState> {
        iris_redis::topology::state(&self.0).await
    }

    async fn make_main(&self, address: &str) -> DomainResult<()> {
        let seed = self.0.first().map_or("", String::as_str);
        iris_redis::topology::make_main(seed, address).await
    }
}

#[derive(Default)]
struct Memory {
    /// The copy that should move, and since when.
    wanted: Option<(String, Instant)>,
    attempt: Option<Instant>,
}

pub struct ValkeyJob {
    cluster: Arc<dyn ValkeyCluster>,
    leadership: Arc<dyn Leadership>,
    state: watch::Sender<ValkeyState>,
    memory: Mutex<Memory>,
}

impl std::fmt::Debug for ValkeyJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ValkeyJob").finish_non_exhaustive()
    }
}

impl ValkeyJob {
    /// `seeds`: the addresses of the members, with the password.
    #[must_use]
    pub fn new(
        seeds: Vec<String>,
        leadership: Arc<dyn Leadership>,
    ) -> (Self, watch::Receiver<ValkeyState>) {
        Self::with(Arc::new(Seeds(seeds)), leadership)
    }

    #[must_use]
    pub fn with(
        cluster: Arc<dyn ValkeyCluster>,
        leadership: Arc<dyn Leadership>,
    ) -> (Self, watch::Receiver<ValkeyState>) {
        let (state, receiver) = watch::channel(ValkeyState::default());
        let job = Self {
            cluster,
            leadership,
            state,
            memory: Mutex::default(),
        };
        (job, receiver)
    }

    /// The copy to move now. Each node counts, also the attempts of the leader, so a new leader
    /// neither starts again nor tries too early.
    fn due(&self, state: &ValkeyState) -> Option<String> {
        let mut memory = self
            .memory
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(copy) = state.to_move().map(|m| m.address.clone()) else {
            memory.wanted = None;
            return None;
        };
        let now = Instant::now();
        let since = match &memory.wanted {
            Some((before, since)) if *before == copy => *since,
            _ => now,
        };
        memory.wanted = Some((copy.clone(), since));
        let waits = memory
            .attempt
            .is_some_and(|at| now - at < NEXT_ATTEMPT_AFTER);
        if now - since < STEADY_FOR || waits {
            return None;
        }
        memory.attempt = Some(now);
        self.leadership.is_leader().then_some(copy)
    }
}

#[async_trait]
impl Job for ValkeyJob {
    fn name(&self) -> String {
        "valkey_cluster".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let state = match self.cluster.state().await {
            Ok(state) => state,
            Err(e) => {
                // The members stay, so the page still tells which ones there are.
                self.state.send_modify(|s| {
                    s.problem = Some("no member answers".into());
                    s.members.iter_mut().for_each(|m| m.up = false);
                });
                self.due(&ValkeyState::default());
                return Err(e);
            }
        };
        let due = self.due(&state);
        self.state.send_replace(state);
        let Some(copy) = due else { return Ok(()) };
        self.cluster.make_main(&copy).await?;
        tracing::info!(member = %copy, "valkey: a main instance moves here, so that every server has one again");
        Ok(())
    }
}
