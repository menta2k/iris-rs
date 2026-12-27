//! The daily retention job.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{Duration, Utc};
use iris_core::entity::RetentionPolicy;
use iris_core::{DomainError, DomainResult, RetentionRepository, RetentionResult, RetentionState};
use iris_workers::{Job, RetentionJob};

struct Fake {
    state: Mutex<RetentionState>,
    result: DomainResult<Option<String>>,
    runs: AtomicUsize,
}

#[async_trait]
impl RetentionRepository for Fake {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        Ok(vec![])
    }
    async fn upsert(&self, _: &str, _: i32, _: i32) -> DomainResult<RetentionPolicy> {
        Err(DomainError::internal("unused"))
    }
    async fn state(&self) -> DomainResult<RetentionState> {
        Ok(self.state.lock().unwrap().clone())
    }
    async fn confirm(&self) -> DomainResult<()> {
        Ok(())
    }
    async fn run(&self) -> DomainResult<Vec<RetentionResult>> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.state.lock().unwrap().last_run_at = Some(Utc::now());
        Ok(vec![RetentionResult {
            table: "mail_records".into(),
            dropped: 1,
            compressed: 0,
            freed_bytes: 0,
            error: self.result.clone()?,
        }])
    }
}

fn fake(confirmed: bool, result: DomainResult<Option<String>>) -> (Arc<Fake>, RetentionJob) {
    let fake = Arc::new(Fake {
        state: Mutex::new(RetentionState {
            confirmed_at: confirmed.then(Utc::now),
            last_run_at: None,
            last_result: None,
        }),
        result,
        runs: AtomicUsize::new(0),
    });
    (fake.clone(), RetentionJob::new(fake))
}

#[tokio::test]
async fn runs_once_a_day() {
    let (repo, job) = fake(true, Ok(None));
    assert_eq!(job.name(), "retention");
    job.tick().await.unwrap();
    job.tick().await.unwrap();
    assert_eq!(repo.runs.load(Ordering::SeqCst), 1);
    repo.state.lock().unwrap().last_run_at = Some(Utc::now() - Duration::hours(25));
    job.tick().await.unwrap();
    assert_eq!(repo.runs.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn waits_for_confirmation() {
    let (repo, job) = fake(false, Ok(None));
    job.tick().await.unwrap();
    assert_eq!(repo.runs.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn reports_failures_but_not_a_run_in_progress() {
    let (_, job) = fake(true, Ok(Some("disk full".into())));
    let e = job.tick().await.unwrap_err();
    assert!(e.message.contains("mail_records: disk full"));
    let (_, job) = fake(true, Err(DomainError::conflict("already running")));
    job.tick().await.unwrap();
}
