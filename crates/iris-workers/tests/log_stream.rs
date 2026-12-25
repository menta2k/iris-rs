//! T062 — the log-stream ingestor persists records idempotently (dedupe on
//! `mail_records.kumo_id`) and auto-suppresses hard-bounce recipients.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::MailRecord;
use iris_core::{
    DomainError, DomainResult, MailRecordFilter, MailRecordRepository, NewMailRecord, Page,
    Pagination, Suppressor,
};
use iris_workers::{IngestSettings, LogIngestor};
use serde_json::json;
use uuid::Uuid;

#[derive(Default)]
struct FakeMailRepo {
    seen: Mutex<HashSet<String>>,
    count: Mutex<usize>,
}

#[async_trait]
impl MailRecordRepository for FakeMailRepo {
    async fn insert(&self, rec: NewMailRecord) -> DomainResult<bool> {
        let mut seen = self.seen.lock().unwrap();
        if seen.insert(rec.kumo_id.clone()) {
            *self.count.lock().unwrap() += 1;
            Ok(true)
        } else {
            Ok(false) // duplicate
        }
    }
    async fn list(&self, _f: MailRecordFilter, _p: Pagination) -> DomainResult<Page<MailRecord>> {
        Err(DomainError::internal("not used"))
    }
    async fn get(&self, _id: Uuid) -> DomainResult<MailRecord> {
        Err(DomainError::internal("not used"))
    }
    async fn next_attempt(&self, _id: Uuid) -> DomainResult<Option<chrono::DateTime<chrono::Utc>>> {
        Ok(None)
    }
}

#[derive(Default)]
struct FakeSuppressor {
    entries: Mutex<HashMap<String, String>>,
}

#[async_trait]
impl Suppressor for FakeSuppressor {
    async fn suppress(&self, address: &str, reason: &str, _ttl: Option<u64>) -> DomainResult<()> {
        self.entries
            .lock()
            .unwrap()
            .insert(address.to_string(), reason.to_string());
        Ok(())
    }
}

fn ingestor(
    repo: Arc<FakeMailRepo>,
    sup: Arc<FakeSuppressor>,
    settings: IngestSettings,
) -> LogIngestor {
    LogIngestor::new(repo, sup, settings)
}

#[tokio::test]
async fn persists_idempotently_on_kumo_id() {
    let repo = Arc::new(FakeMailRepo::default());
    let sup = Arc::new(FakeSuppressor::default());
    let ing = ingestor(repo.clone(), sup, IngestSettings::default());

    let rec = json!({ "type": "Delivery", "id": "dup-1", "recipient": "a@b.c" });
    let first = ing.ingest(&rec).await.unwrap();
    let second = ing.ingest(&rec).await.unwrap(); // redelivery

    assert!(first.inserted);
    assert!(
        !second.inserted,
        "second delivery of same kumo_id is a no-op"
    );
    assert_eq!(*repo.count.lock().unwrap(), 1, "exactly one row persisted");
}

#[tokio::test]
async fn hard_bounce_creates_suppression() {
    let repo = Arc::new(FakeMailRepo::default());
    let sup = Arc::new(FakeSuppressor::default());
    let ing = ingestor(repo, sup.clone(), IngestSettings::default());

    let bounce = json!({ "type": "Bounce", "id": "b-1", "recipient": "dead@bad.example" });
    let out = ing.ingest(&bounce).await.unwrap();

    assert!(out.suppressed);
    assert_eq!(
        sup.entries
            .lock()
            .unwrap()
            .get("dead@bad.example")
            .map(String::as_str),
        Some("hard-bounce"),
    );
}

#[tokio::test]
async fn duplicate_hard_bounce_suppresses_once() {
    let repo = Arc::new(FakeMailRepo::default());
    let sup = Arc::new(FakeSuppressor::default());
    let ing = ingestor(repo, sup.clone(), IngestSettings::default());

    let bounce = json!({ "type": "Bounce", "id": "b-2", "recipient": "x@y.z" });
    let first = ing.ingest(&bounce).await.unwrap();
    let second = ing.ingest(&bounce).await.unwrap();

    assert!(first.suppressed);
    assert!(
        !second.suppressed,
        "redelivered bounce does not re-suppress"
    );
}

/// A repository that always fails to persist — simulates Postgres unreachable.
#[derive(Default)]
struct DownMailRepo;

#[async_trait]
impl MailRecordRepository for DownMailRepo {
    async fn insert(&self, _rec: NewMailRecord) -> DomainResult<bool> {
        Err(DomainError::dependency("postgres unreachable"))
    }
    async fn list(&self, _f: MailRecordFilter, _p: Pagination) -> DomainResult<Page<MailRecord>> {
        Err(DomainError::internal("not used"))
    }
    async fn get(&self, _id: Uuid) -> DomainResult<MailRecord> {
        Err(DomainError::internal("not used"))
    }
    async fn next_attempt(&self, _id: Uuid) -> DomainResult<Option<chrono::DateTime<chrono::Utc>>> {
        Ok(None)
    }
}

#[tokio::test]
async fn ingest_propagates_persist_failure_so_worker_leaves_entry_pending() {
    // US2 ack-gating gate condition (research D2): when the database is down,
    // ingest() MUST return Err. The log-stream worker only acks on Ok, so a
    // failed entry stays pending in the consumer group and is redelivered —
    // never silently acked and lost.
    let ing = LogIngestor::new(
        Arc::new(DownMailRepo),
        Arc::new(FakeSuppressor::default()),
        IngestSettings::default(),
    );
    let rec = json!({ "type": "Delivery", "id": "pg-down-1", "recipient": "a@b.c" });
    assert!(
        ing.ingest(&rec).await.is_err(),
        "a persist failure must surface as Err so the worker does not ack",
    );
}

#[tokio::test]
async fn auto_suppress_can_be_disabled() {
    let repo = Arc::new(FakeMailRepo::default());
    let sup = Arc::new(FakeSuppressor::default());
    let settings = IngestSettings {
        auto_suppress_hard_bounces: false,
        suppression_ttl_secs: None,
    };
    let ing = ingestor(repo, sup.clone(), settings);

    let bounce = json!({ "type": "Bounce", "id": "b-3", "recipient": "x@y.z" });
    let out = ing.ingest(&bounce).await.unwrap();

    assert!(!out.suppressed);
    assert!(sup.entries.lock().unwrap().is_empty());
}

// Spec 004 US3 / FR-021: the redis-direct log transport XADDs `record` =
// `message:get_data()`, the SAME bytes the HTTP path POSTs (and the bridge then
// XADDs). The consumer reads the `record` field and parses it identically for
// both transports, so switching transport changes nothing downstream. This mirrors
// the consumer's own parse step (serde_json::from_str on the `record` field).
#[tokio::test]
async fn redis_direct_record_ingests_identically_to_http_path() {
    use iris_core::parse_record;

    let repo = Arc::new(FakeMailRepo::default());
    let sup = Arc::new(FakeSuppressor::default());
    let ing = ingestor(repo.clone(), sup.clone(), IngestSettings::default());

    // A kumo log record exactly as `message:get_data()` serializes it — the single
    // `record` field value both transports put on the stream.
    let record_field = r#"{"type":"Bounce","id":"xport-1","recipient":"gone@dead.example","response":"550 no such user"}"#;

    // The consumer does exactly this: from_str on the `record` field, then ingest.
    let value: serde_json::Value = serde_json::from_str(record_field).unwrap();
    // parse_record accepts the same shape (no transport-specific field).
    assert!(parse_record(&value).is_ok());
    let out = ing.ingest(&value).await.unwrap();

    assert!(out.inserted, "record persisted regardless of transport");
    assert!(
        out.suppressed,
        "hard bounce auto-suppressed as on the HTTP path"
    );
    assert_eq!(*repo.count.lock().unwrap(), 1);
    assert_eq!(
        sup.entries
            .lock()
            .unwrap()
            .get("gone@dead.example")
            .map(String::as_str),
        Some("hard-bounce"),
    );
}
