//! Runs workers and restarts them when they fail or panic (spec FR-045, spec
//! 009 D4/D10). The delay between restarts doubles up to 30 seconds and starts
//! over once a worker has been healthy for a minute. The state of every worker
//! is kept in a [`WorkerRegistry`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::{DomainResult, MAX_WORKER_ERROR_CHARS};
use rand::Rng;
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// Longest pause between restarts (FR-007).
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// A worker that ran this long is considered recovered.
const HEALTHY_AFTER: Duration = Duration::from_secs(60);
/// An unchanged error is recorded again only after this long (FR-016).
const REPEAT_ERROR_AFTER: Duration = Duration::from_secs(300);

/// A supervised background task. `run` is long-running; returning `Ok(())` means
/// a graceful stop (no restart), `Err` or a panic triggers a restart.
#[async_trait]
pub trait Worker: Send + Sync + 'static {
    fn name(&self) -> String;
    /// Must call [`WorkerContext::beat`] at least once a minute while healthy.
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()>;
}

/// Sink for worker failures (spec FR-040). `iris-db` implements this against the
/// `worker_error_logs` hypertable; a logging-only default is provided here.
#[async_trait]
pub trait WorkerErrorSink: Send + Sync + 'static {
    async fn record(&self, worker: &str, error: &str);
}

/// A sink that only logs.
#[derive(Debug, Default)]
pub struct TracingSink;

#[async_trait]
impl WorkerErrorSink for TracingSink {
    async fn record(&self, worker: &str, error: &str) {
        tracing::error!(worker, "worker failure: {error}");
    }
}

/// Where a worker is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerState {
    /// Started, but has not reported a heartbeat yet.
    Starting,
    Running,
    /// Failed; waiting for the next attempt.
    Waiting,
    /// Finished on purpose.
    Stopped,
}

impl WorkerState {
    /// The stored form (`worker_status.state`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Stopped => "stopped",
        }
    }
}

/// The current status of one worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSnapshot {
    pub worker: String,
    pub state: WorkerState,
    pub started_at: DateTime<Utc>,
    pub heartbeat_at: DateTime<Utc>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub restarts: u64,
    pub last_error: Option<String>,
}

impl WorkerSnapshot {
    fn starting(worker: &str) -> Self {
        let now = Utc::now();
        Self {
            worker: worker.to_string(),
            state: WorkerState::Starting,
            started_at: now,
            heartbeat_at: now,
            last_success_at: None,
            restarts: 0,
            last_error: None,
        }
    }
}

/// The status of every worker in this process. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct WorkerRegistry {
    workers: Arc<Mutex<BTreeMap<String, WorkerSnapshot>>>,
}

impl WorkerRegistry {
    /// All workers, ordered by name.
    #[must_use]
    pub fn snapshot(&self) -> Vec<WorkerSnapshot> {
        self.lock().values().cloned().collect()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, WorkerSnapshot>> {
        // Every update leaves the map consistent, so a poisoned lock is usable.
        self.workers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replace a worker's status with `change` applied to the current one.
    fn update(&self, worker: &str, change: impl FnOnce(WorkerSnapshot) -> WorkerSnapshot) {
        let mut workers = self.lock();
        let current = workers
            .get(worker)
            .cloned()
            .unwrap_or_else(|| WorkerSnapshot::starting(worker));
        workers.insert(worker.to_string(), change(current));
    }

    fn restarts(&self, worker: &str) -> u64 {
        self.lock().get(worker).map_or(0, |w| w.restarts)
    }
}

/// Passed to [`Worker::run`] so a worker can report how it is doing.
#[derive(Debug, Clone)]
pub struct WorkerContext {
    worker: String,
    registry: WorkerRegistry,
}

impl WorkerContext {
    /// A context that reports to nobody, for running a worker on its own.
    #[must_use]
    pub fn detached() -> Self {
        Self {
            worker: "detached".into(),
            registry: WorkerRegistry::default(),
        }
    }

    /// "Still alive": call once per loop.
    pub fn beat(&self) {
        self.registry.update(&self.worker, |s| WorkerSnapshot {
            state: WorkerState::Running,
            heartbeat_at: Utc::now(),
            ..s
        });
    }

    /// "Finished a piece of work."
    pub fn success(&self) {
        self.registry.update(&self.worker, |s| WorkerSnapshot {
            last_success_at: Some(Utc::now()),
            ..s
        });
    }

    /// How often this worker was restarted since the process started.
    #[must_use]
    pub fn restarts(&self) -> u64 {
        self.registry.restarts(&self.worker)
    }
}

/// Decides which failures are worth a row in Worker Errors.
#[derive(Debug, Default)]
struct ErrorThrottle {
    last: Option<(String, Instant)>,
}

impl ErrorThrottle {
    fn should_record(&mut self, error: &str) -> bool {
        let repeated = matches!(&self.last, Some((text, at))
            if text == error && at.elapsed() < REPEAT_ERROR_AFTER);
        if !repeated {
            self.last = Some((error.to_string(), Instant::now()));
        }
        !repeated
    }
}

/// Spawns and restarts workers.
#[derive(Clone)]
pub struct Supervisor {
    sink: Arc<dyn WorkerErrorSink>,
    first_backoff: Duration,
    registry: WorkerRegistry,
}

impl std::fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Supervisor")
            .field("first_backoff", &self.first_backoff)
            .finish_non_exhaustive()
    }
}

impl Supervisor {
    /// `first_backoff` is the pause after the first failure; it doubles from there.
    #[must_use]
    pub fn new(sink: Arc<dyn WorkerErrorSink>, first_backoff: Duration) -> Self {
        Self {
            sink,
            first_backoff,
            registry: WorkerRegistry::default(),
        }
    }

    /// The live status of all workers spawned by this supervisor.
    #[must_use]
    pub fn registry(&self) -> WorkerRegistry {
        self.registry.clone()
    }

    /// Spawn `worker`, restarting it on panic or error after a pause. The
    /// returned handle completes only when the worker stops gracefully.
    pub fn spawn(&self, worker: Arc<dyn Worker>) -> JoinHandle<()> {
        let supervisor = self.clone();
        tokio::spawn(async move { supervisor.supervise(worker).await })
    }

    async fn supervise(&self, worker: Arc<dyn Worker>) {
        let name = worker.name();
        let mut throttle = ErrorThrottle::default();
        let mut failures: u32 = 0;
        self.set_state(&name, WorkerState::Starting);
        loop {
            let started = Instant::now();
            let ctx = WorkerContext {
                worker: name.clone(),
                registry: self.registry.clone(),
            };
            let w = worker.clone();
            // Run inside a child task so a panic is caught as a JoinError.
            let error = match tokio::spawn(async move { w.run(&ctx).await }).await {
                Ok(Ok(())) => {
                    tracing::info!(worker = %name, "worker stopped gracefully");
                    break;
                }
                Ok(Err(e)) => without_credentials(&e.to_string()),
                Err(e) if e.is_panic() => "worker panicked".to_string(),
                // Task cancelled (runtime shutdown).
                Err(_) => break,
            };

            if started.elapsed() >= HEALTHY_AFTER {
                failures = 0;
            }
            let pause = backoff(self.first_backoff, failures);
            failures = failures.saturating_add(1);
            self.registry.update(&name, |s| WorkerSnapshot {
                state: WorkerState::Waiting,
                heartbeat_at: Utc::now(),
                restarts: s.restarts + 1,
                last_error: Some(error.chars().take(MAX_WORKER_ERROR_CHARS).collect()),
                ..s
            });
            if throttle.should_record(&error) {
                self.sink.record(&name, &error).await;
            } else {
                tracing::debug!(worker = %name, ?pause, "worker still failing: {error}");
            }
            tokio::time::sleep(pause).await;
            self.registry.update(&name, |s| WorkerSnapshot {
                started_at: Utc::now(),
                ..s
            });
        }
        self.set_state(&name, WorkerState::Stopped);
    }

    fn set_state(&self, name: &str, state: WorkerState) {
        self.registry.update(name, |s| WorkerSnapshot {
            state,
            heartbeat_at: Utc::now(),
            ..s
        });
    }
}

/// `error` with the user name and password of any URL in it blanked out: errors
/// are shown to everyone who may see the workers.
fn without_credentials(error: &str) -> String {
    let hide = |word: &str| match (word.find("://"), word.rfind('@')) {
        (Some(start), Some(at)) if start + 3 <= at => {
            format!("{}***{}", &word[..start + 3], &word[at..])
        }
        _ => word.to_string(),
    };
    error.split(' ').map(hide).collect::<Vec<_>>().join(" ")
}

/// The pause before retry number `failures`: doubling, capped, and shortened by
/// up to a fifth at random so nodes do not retry in step.
fn backoff(first: Duration, failures: u32) -> Duration {
    let full = first
        .saturating_mul(2_u32.saturating_pow(failures.min(16)))
        .min(MAX_BACKOFF);
    full.mul_f64(rand::thread_rng().gen_range(0.8..=1.0))
}
