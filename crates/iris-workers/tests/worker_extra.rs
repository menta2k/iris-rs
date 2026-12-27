//! The periodic worker: its name and one tick.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::entity::RetentionPolicy;
use iris_core::{DomainError, DomainResult, RetentionRepository};
use iris_workers::{PeriodicWorker, RetentionRunner, Worker};

struct EmptyRetention;
#[async_trait]
impl RetentionRepository for EmptyRetention {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        Ok(vec![])
    }
    async fn upsert(&self, _: &str, _: i32, _: i32) -> DomainResult<RetentionPolicy> {
        Err(DomainError::internal("x"))
    }
}

#[tokio::test]
async fn periodic_worker_names_and_runs_one_tick() {
    let hb = PeriodicWorker::heartbeat("sysmon", Duration::from_millis(5));
    assert_eq!(hb.name(), "sysmon");

    let runner = Arc::new(RetentionRunner::new(Arc::new(EmptyRetention)));
    let ret = PeriodicWorker::retention(runner, Duration::from_millis(5));
    assert_eq!(ret.name(), "retention");

    // run() loops forever; let it execute at least one tick + sleep, then cancel.
    let handle =
        tokio::spawn(async move { ret.run(&iris_workers::WorkerContext::detached()).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    handle.abort();
    assert!(handle.await.unwrap_err().is_cancelled());
}
