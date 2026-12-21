//! T030b — the supervisor survives a worker panic, restarts it, and records the
//! failure to the error sink (spec FR-045, SC-009).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult};
use iris_workers::{Supervisor, Worker, WorkerErrorSink};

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
    async fn run(&self) -> DomainResult<()> {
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
