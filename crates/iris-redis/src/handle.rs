//! A shared Redis connection that is established on first use (spec 009 D4).
//!
//! Everything in the process that needs Redis holds a clone of one handle, so
//! the start order of Iris and Redis does not matter: a caller gets an error
//! while Redis is away and simply succeeds once it is back. After the first
//! connection the underlying manager reconnects by itself.

use std::sync::Arc;
use std::time::{Duration, Instant};

use iris_core::DomainError;
use tokio::sync::Mutex;

use crate::conn::IrisConn;

/// After a failed attempt, callers get the same error for this long instead of
/// each waiting for its own connection timeout.
const RETRY_PAUSE: Duration = Duration::from_secs(1);

#[derive(Clone)]
enum Target {
    /// An already established connection.
    Ready,
    Single(String),
    Cluster(Vec<String>),
}

enum State {
    Idle,
    Connected(IrisConn),
    Failed { at: Instant, error: DomainError },
}

struct Inner {
    target: Target,
    state: Mutex<State>,
}

/// Cheap to clone; all clones share one connection.
#[derive(Clone)]
pub struct RedisHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for RedisHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Connection URLs carry the password, so only the mode is printed.
        f.write_str(match self.inner.target {
            Target::Ready => "RedisHandle::Ready",
            Target::Single(_) => "RedisHandle::Single",
            Target::Cluster(_) => "RedisHandle::Cluster",
        })
    }
}

impl RedisHandle {
    fn new(target: Target, state: State) -> Self {
        Self {
            inner: Arc::new(Inner {
                target,
                state: Mutex::new(state),
            }),
        }
    }

    /// A handle for a single node. Does not connect yet.
    #[must_use]
    pub fn single(url: impl Into<String>) -> Self {
        Self::new(Target::Single(url.into()), State::Idle)
    }

    /// A handle for a cluster, given its seed nodes. Does not connect yet.
    #[must_use]
    pub fn cluster(nodes: Vec<String>) -> Self {
        Self::new(Target::Cluster(nodes), State::Idle)
    }

    /// The shared connection, established now if necessary.
    ///
    /// # Errors
    /// Dependency error while Redis is unreachable. Bounded by the connection
    /// timeout, so a caller never hangs.
    pub async fn get(&self) -> Result<IrisConn, DomainError> {
        let mut state = self.inner.state.lock().await;
        match &*state {
            State::Connected(conn) => return Ok(conn.clone()),
            State::Failed { at, error } if at.elapsed() < RETRY_PAUSE => return Err(error.clone()),
            State::Idle | State::Failed { .. } => {}
        }
        let attempt = match &self.inner.target {
            Target::Single(url) => crate::connect(url).await,
            Target::Cluster(nodes) => crate::connect_cluster(nodes.clone()).await,
            Target::Ready => Err(DomainError::internal("redis handle lost its connection")),
        };
        *state = match &attempt {
            Ok(conn) => State::Connected(conn.clone()),
            Err(error) => State::Failed {
                at: Instant::now(),
                error: error.clone(),
            },
        };
        attempt
    }
}

impl From<IrisConn> for RedisHandle {
    fn from(conn: IrisConn) -> Self {
        Self::new(Target::Ready, State::Connected(conn))
    }
}
