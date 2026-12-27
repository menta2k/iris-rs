//! Redis-driven stream-worker loop coverage (T123). Each test connects a real
//! Consumer (so the group is created at `$`), produces one entry, runs the
//! worker's `run()` loop until the effect lands, then aborts the loop. Verifies
//! the read → decode → ingest → ack path end-to-end. Requires dev Redis; skips
//! if unreachable (same gate as the streams/cache tests).

use std::io::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::entity::{DmarcReport, RspamdResult};
use iris_core::model::{Page, Pagination};
use iris_core::{
    AuditRecord, AuditRepository, DmarcRepository, DomainError, DomainResult, NewAuditEntry,
    RspamdRepository,
};
use iris_mta::StubMta;
use iris_redis::{connect, Consumer, StreamProducer};
use iris_testkit::{test_redis_url, unique};
use iris_workers::{
    DmarcIngestor, DmarcWorker, RspamdIngestor, RspamdWorker, ServiceControlWorker,
    ServiceController, Worker, WorkerContext,
};
use serde_json::{json, Value};

async fn redis_or_skip() -> Option<iris_redis::IrisConn> {
    connect(&test_redis_url()).await.ok()
}

/// Spawn `worker.run()`, poll `ready` until true (≤3s), then abort the loop.
async fn drive_until<W, F>(worker: W, ready: F)
where
    W: Worker + Send + 'static,
    F: Fn() -> bool,
{
    let handle = tokio::spawn(async move { worker.run(&WorkerContext::detached()).await });
    for _ in 0..60 {
        if ready() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    handle.abort();
    assert!(
        ready(),
        "worker did not process the entry within the deadline"
    );
}

// ---- rspamd ----

#[derive(Default)]
struct FakeRspamd {
    rows: Mutex<Vec<(String, f64, String)>>,
}
#[async_trait]
impl RspamdRepository for FakeRspamd {
    async fn record(&self, id: &str, score: f64, action: &str, _: Value) -> DomainResult<()> {
        self.rows
            .lock()
            .unwrap()
            .push((id.to_string(), score, action.to_string()));
        Ok(())
    }
    async fn list(&self, _: Pagination) -> DomainResult<Page<RspamdResult>> {
        Err(DomainError::internal("unused"))
    }
}

#[tokio::test]
async fn rspamd_worker_consumes_and_persists() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let key = unique("iris.test.rspamd");
    let consumer = Consumer::connect(conn.clone(), &key, "g", "c")
        .await
        .unwrap();
    let repo = Arc::new(FakeRspamd::default());
    let worker = RspamdWorker::new(consumer, RspamdIngestor::new(repo.clone()));

    let result = json!({ "message_id": "m-1", "score": 7.5, "action": "reject" }).to_string();
    StreamProducer::new(conn, &key)
        .produce(&[("result", &result)])
        .await
        .unwrap();

    let r = repo.clone();
    drive_until(worker, move || !r.rows.lock().unwrap().is_empty()).await;
    let rows = repo.rows.lock().unwrap();
    assert_eq!(rows[0], ("m-1".to_string(), 7.5, "reject".to_string()));
}

// ---- service-control ----

#[derive(Default)]
struct FakeAudit {
    actions: Mutex<Vec<String>>,
}
#[async_trait]
impl AuditRepository for FakeAudit {
    async fn record(&self, e: NewAuditEntry) -> DomainResult<()> {
        self.actions.lock().unwrap().push(e.action);
        Ok(())
    }
    async fn list(&self, _: Pagination) -> DomainResult<Page<AuditRecord>> {
        Err(DomainError::internal("unused"))
    }
}

#[tokio::test]
async fn service_control_worker_executes_and_audits() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let key = unique("iris.test.svc");
    let consumer = Consumer::connect(conn.clone(), &key, "g", "c")
        .await
        .unwrap();
    let mta = Arc::new(StubMta::new("/tmp/policy.lua", true));
    let audit = Arc::new(FakeAudit::default());
    let worker = ServiceControlWorker::new(consumer, ServiceController::new(mta, audit.clone()));

    let cmd = json!({ "command": "suspend_queue", "queue": "example.com" }).to_string();
    StreamProducer::new(conn, &key)
        .produce(&[("command", &cmd)])
        .await
        .unwrap();

    let a = audit.clone();
    drive_until(worker, move || !a.actions.lock().unwrap().is_empty()).await;
    assert_eq!(
        audit.actions.lock().unwrap()[0],
        "service-control:suspend_queue"
    );
}

// ---- dmarc ----

#[derive(Default)]
struct FakeDmarc {
    stored: Mutex<Vec<DmarcReport>>,
}
#[async_trait]
impl DmarcRepository for FakeDmarc {
    async fn upsert_report(&self, report: &DmarcReport) -> DomainResult<()> {
        self.stored.lock().unwrap().push(report.clone());
        Ok(())
    }
    async fn list_reports(&self, _: Pagination) -> DomainResult<Page<DmarcReport>> {
        Err(DomainError::internal("x"))
    }
    async fn domains(&self) -> DomainResult<Vec<(String, i64)>> {
        Ok(vec![])
    }
}

#[tokio::test]
async fn dmarc_worker_consumes_gzip_report() {
    let Some(conn) = redis_or_skip().await else {
        return;
    };
    let key = unique("iris.test.dmarc");
    let consumer = Consumer::connect(conn.clone(), &key, "g", "c")
        .await
        .unwrap();
    let repo = Arc::new(FakeDmarc::default());
    let worker = DmarcWorker::new(consumer, DmarcIngestor::new(repo.clone()));

    let xml = r#"<feedback><report_metadata><org_name>mail.example</org_name><report_id>rid-9</report_id></report_metadata><policy_published><domain>example.com</domain></policy_published><record><row><source_ip>1.2.3.4</source_ip><count>2</count><policy_evaluated><disposition>none</disposition><dkim>pass</dkim><spf>pass</spf></policy_evaluated></row></record></feedback>"#;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(xml.as_bytes()).unwrap();
    let b64 = B64.encode(enc.finish().unwrap());
    StreamProducer::new(conn, &key)
        .produce(&[("report_b64", &b64)])
        .await
        .unwrap();

    let r = repo.clone();
    drive_until(worker, move || !r.stored.lock().unwrap().is_empty()).await;
    assert_eq!(
        repo.stored.lock().unwrap()[0].report_id.as_deref(),
        Some("rid-9")
    );
}
