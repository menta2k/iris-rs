//! Spec 009 US4 — a node keeps publishing the status of its workers.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::{DomainError, DomainResult, WorkerStatus, WorkerStatusRepository};
use iris_workers::{StatusPublisher, Supervisor, TracingSink, Worker, WorkerContext};

#[derive(Default)]
struct Store {
    published: Mutex<Vec<Vec<WorkerStatus>>>,
    down: Mutex<bool>,
}

#[async_trait]
impl WorkerStatusRepository for Store {
    async fn publish(&self, _: &str, _: DateTime<Utc>, w: &[WorkerStatus]) -> DomainResult<()> {
        if *self.down.lock().unwrap() {
            return Err(DomainError::dependency("down"));
        }
        self.published.lock().unwrap().push(w.to_vec());
        Ok(())
    }
    async fn list(&self) -> DomainResult<Vec<WorkerStatus>> {
        Ok(vec![])
    }
    async fn pending_suppression_syncs(&self) -> DomainResult<i64> {
        Ok(0)
    }
}

/// Fails with a connection URL in the message.
struct Failing;
#[async_trait]
impl Worker for Failing {
    fn name(&self) -> String {
        "failing".into()
    }
    async fn run(&self, _: &WorkerContext) -> DomainResult<()> {
        Err(DomainError::dependency(
            "cannot reach redis://:p@ss/word@cache:6379/0 now",
        ))
    }
}

#[tokio::test(start_paused = true)]
async fn status_is_published_through_outages_and_at_shutdown() {
    let supervisor = Supervisor::new(Arc::new(TracingSink), Duration::from_secs(1));
    supervisor.spawn(Arc::new(Failing));
    let store = Arc::new(Store::default());
    let publisher = StatusPublisher::new(store.clone(), supervisor.registry(), "n1");
    let running = publisher.clone();
    tokio::spawn(async move { running.run().await });

    tokio::time::sleep(Duration::from_secs(35)).await;
    assert!(store.published.lock().unwrap().len() >= 3);
    *store.down.lock().unwrap() = true;
    tokio::time::sleep(Duration::from_secs(60)).await;
    *store.down.lock().unwrap() = false;
    store.published.lock().unwrap().clear();
    tokio::time::sleep(Duration::from_secs(11)).await;

    let last = store.published.lock().unwrap().last().unwrap()[0].clone();
    assert_eq!(
        (last.node_id.as_str(), last.state.as_str()),
        ("n1", "waiting")
    );
    assert!(last.restarts > 1);
    let error = last.last_error.unwrap();
    assert!(error.contains("redis://***@cache:6379/0 now"), "{error}");

    publisher.publish_stopped().await.unwrap();
    let last = store.published.lock().unwrap().last().unwrap()[0].clone();
    assert_eq!(last.state, "stopped");
}
