//! T030b — the supervisor survives a worker panic, restarts it, and records the
//! failure to the error sink (spec FR-045, SC-009).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult};
use iris_workers::{Supervisor, Worker, WorkerContext, WorkerErrorSink, WorkerState};

/// Records every failure message.
#[derive(Default)]
struct RecordingSink {
    entries: Mutex<Vec<(String, String)>>,
}

#[async_trait]
impl WorkerErrorSink for RecordingSink {
    async fn record(&self, worker: &str, error: &str) {
        self.entries
            .lock()
            .unwrap()
            .push((worker.to_string(), error.to_string()));
    }
}

/// Panics on the first run, errors on the second, succeeds on the third.
struct FlakyWorker {
    attempts: AtomicUsize,
}

#[async_trait]
impl Worker for FlakyWorker {
    fn name(&self) -> String {
        "flaky".into()
    }
    async fn run(&self, _ctx: &WorkerContext) -> DomainResult<()> {
        match self.attempts.fetch_add(1, Ordering::SeqCst) {
            0 => panic!("boom"),
            1 => Err(DomainError::dependency("transient")),
            _ => Ok(()),
        }
    }
}

#[tokio::test]
async fn supervisor_restarts_after_panic_and_records() {
    let sink = Arc::new(RecordingSink::default());
    let sup = Supervisor::new(sink.clone(), Duration::from_millis(5));
    let worker = Arc::new(FlakyWorker {
        attempts: AtomicUsize::new(0),
    });

    // The handle completes only once the worker stops gracefully (3rd attempt).
    let handle = sup.spawn(worker.clone());
    tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("supervisor should finish once the worker stops gracefully")
        .expect("supervisor task should not itself panic");

    // Exactly two failures recorded (panic, then error); the process survived.
    let entries = sink.entries.lock().unwrap();
    assert_eq!(entries.len(), 2, "two failures recorded, got {entries:?}");
    assert_eq!(entries[0].0, "flaky");
    assert!(entries[0].1.contains("panic"));
    assert!(entries[1].1.contains("transient"));
    assert_eq!(worker.attempts.load(Ordering::SeqCst), 3);
}

/// Fails every run with the same text, `healthy_for` after reporting a beat.
struct FailingWorker {
    starts: Mutex<Vec<tokio::time::Instant>>,
    healthy_for: Duration,
    healthy_runs: usize,
}

#[async_trait]
impl Worker for FailingWorker {
    fn name(&self) -> String {
        "failing".into()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        let n = {
            let mut starts = self.starts.lock().unwrap();
            starts.push(tokio::time::Instant::now());
            starts.len()
        };
        if n == self.healthy_runs {
            ctx.beat();
            tokio::time::sleep(self.healthy_for).await;
        }
        Err(DomainError::dependency("redis down"))
    }
}

fn gaps(w: &FailingWorker) -> Vec<Duration> {
    let s = w.starts.lock().unwrap();
    s.windows(2).map(|p| p[1] - p[0]).collect()
}

#[tokio::test(start_paused = true)]
async fn backoff_grows_to_thirty_seconds_and_errors_are_throttled() {
    let sink = Arc::new(RecordingSink::default());
    let sup = Supervisor::new(sink.clone(), Duration::from_secs(1));
    let worker = Arc::new(FailingWorker {
        starts: Mutex::default(),
        healthy_for: Duration::ZERO,
        healthy_runs: usize::MAX,
    });
    let handle = sup.spawn(worker.clone());
    tokio::time::sleep(Duration::from_secs(600)).await;
    handle.abort();

    let gaps = gaps(&worker);
    assert!(gaps[0] <= Duration::from_secs(1), "first retry is quick");
    assert!(gaps[3] > gaps[1], "the delay grows: {gaps:?}");
    assert!(
        gaps.iter().all(|g| *g <= Duration::from_secs(31)),
        "{gaps:?}"
    );
    assert!(gaps.last().unwrap() >= &Duration::from_secs(20), "{gaps:?}");

    // SC-006: a 10-minute outage writes at most 5 rows, not one per retry.
    let recorded = sink.entries.lock().unwrap().len();
    assert!((1..=5).contains(&recorded), "recorded {recorded} rows");
    assert!(gaps.len() > recorded, "it kept retrying meanwhile");
}

#[tokio::test(start_paused = true)]
async fn backoff_resets_after_a_healthy_minute() {
    let sup = Supervisor::new(Arc::new(RecordingSink::default()), Duration::from_secs(1));
    let worker = Arc::new(FailingWorker {
        starts: Mutex::default(),
        healthy_for: Duration::from_secs(61),
        healthy_runs: 8,
    });
    let handle = sup.spawn(worker.clone());
    tokio::time::sleep(Duration::from_secs(400)).await;
    handle.abort();
    let gaps = gaps(&worker);
    assert!(gaps[6] >= Duration::from_secs(20), "backed off: {gaps:?}");
    // Run 8 stays healthy for 61s; the retry after it is quick again.
    assert!(gaps[7] <= Duration::from_secs(62), "reset: {gaps:?}");
}

/// Waits for permission to beat, then to finish.
struct SteppedWorker {
    step: tokio::sync::Semaphore,
}

#[async_trait]
impl Worker for SteppedWorker {
    fn name(&self) -> String {
        "stepped".into()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        self.step.acquire().await.unwrap().forget();
        ctx.beat();
        ctx.success();
        self.step.acquire().await.unwrap().forget();
        if ctx.restarts() == 0 {
            return Err(DomainError::dependency("lost redis"));
        }
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn registry_follows_the_worker_through_its_states() {
    let sup = Supervisor::new(Arc::new(RecordingSink::default()), Duration::from_secs(5));
    let worker = Arc::new(SteppedWorker {
        step: tokio::sync::Semaphore::new(0),
    });
    let handle = sup.spawn(worker.clone());
    let settle = || tokio::time::sleep(Duration::from_millis(10));
    let status = || sup.registry().snapshot().remove(0);

    settle().await;
    assert_eq!(status().state, WorkerState::Starting);
    assert!(status().last_success_at.is_none());

    worker.step.add_permits(1);
    settle().await;
    assert_eq!(status().state, WorkerState::Running);
    assert!(status().last_success_at.is_some());

    worker.step.add_permits(1);
    settle().await;
    let s = status();
    assert_eq!(s.state, WorkerState::Waiting);
    assert_eq!(s.restarts, 1);
    assert!(s.last_error.as_deref().unwrap().contains("lost redis"));

    tokio::time::sleep(Duration::from_secs(6)).await;
    worker.step.add_permits(1);
    settle().await;
    assert_eq!(status().state, WorkerState::Running, "recovered");

    worker.step.add_permits(1);
    settle().await;
    assert_eq!(status().state, WorkerState::Stopped);
    handle.await.unwrap();
}

/// Takes five minutes for the first round, like a big import.
struct SlowSync;
#[async_trait]
impl iris_core::SuppressionProjection for SlowSync {
    async fn sync_pending(&self) -> DomainResult<u64> {
        tokio::time::sleep(Duration::from_secs(300)).await;
        Ok(1)
    }
}

#[tokio::test(start_paused = true)]
async fn a_long_sync_round_keeps_beating() {
    let sup = Supervisor::new(Arc::new(iris_workers::TracingSink), Duration::from_secs(1));
    sup.spawn(Arc::new(iris_workers::SuppressionSyncWorker::new(
        Arc::new(SlowSync),
    )));
    let heartbeat = || sup.registry().snapshot()[0].heartbeat_at;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut last = heartbeat();
    for _ in 0..4 {
        // The wall clock is real; make sure it moves between two beats.
        std::thread::sleep(Duration::from_millis(5));
        tokio::time::sleep(Duration::from_secs(50)).await;
        assert!(heartbeat() > last);
        last = heartbeat();
    }
    assert!(sup.registry().snapshot()[0].last_success_at.is_none());
}
