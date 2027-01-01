//! Additional ingestor coverage (T123): DMARC gzip/base64 round-trip, and the DB error sink — all with in-memory
//! fakes so the pure ingestion logic is exercised without live infrastructure.

use std::io::Write;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use iris_core::entity::{DmarcReport, WorkerError};
use iris_core::model::Page;
use iris_core::{DmarcRepository, DomainError, DomainResult, WorkerErrorRepository};
use iris_workers::dmarc::DmarcIngestor;
use iris_workers::errlog::DbErrorSink;
use iris_workers::WorkerErrorSink;
use serde_json::Value;

// ---- fakes ----

#[derive(Default)]
struct FakeDmarc {
    reports: Mutex<Vec<String>>,
}
#[async_trait]
impl DmarcRepository for FakeDmarc {
    async fn upsert_report(&self, report: &DmarcReport) -> DomainResult<()> {
        self.reports
            .lock()
            .unwrap()
            .push(report.domain.clone().unwrap_or_default());
        Ok(())
    }
    async fn search_reports_in_domain(
        &self,
        _: iris_core::model::Search,
        _: Option<&str>,
    ) -> DomainResult<Page<DmarcReport>> {
        Err(DomainError::internal("x"))
    }
    async fn domains(&self) -> DomainResult<Vec<(String, i64)>> {
        Ok(vec![])
    }
}

#[derive(Default)]
struct FakeWorkerErrors {
    records: Mutex<Vec<(String, String)>>,
}
#[async_trait]
impl WorkerErrorRepository for FakeWorkerErrors {
    async fn record(&self, worker: &str, error: &str, _: Value) -> DomainResult<()> {
        self.records
            .lock()
            .unwrap()
            .push((worker.to_string(), error.to_string()));
        Ok(())
    }
    async fn search(&self, _: iris_core::model::Search) -> DomainResult<Page<WorkerError>> {
        Err(DomainError::internal("x"))
    }
}

// ---- tests ----

#[tokio::test]
async fn dmarc_ingestor_round_trips_gzip_base64() {
    let reports = Arc::new(FakeDmarc::default());
    let ingestor = DmarcIngestor::new(reports.clone());

    let xml = r#"<?xml version="1.0"?>
<feedback>
  <report_metadata><org_name>example.org</org_name><report_id>r-1</report_id></report_metadata>
  <policy_published><domain>sender.example.com</domain></policy_published>
  <record><row><source_ip>192.0.2.1</source_ip><count>3</count>
    <policy_evaluated><disposition>none</disposition><dkim>pass</dkim><spf>pass</spf></policy_evaluated>
  </row></record>
</feedback>"#;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(xml.as_bytes()).unwrap();
    let gz = enc.finish().unwrap();
    let b64 = B64.encode(&gz);

    let domain = ingestor.ingest_b64(&b64).await.unwrap();
    assert_eq!(domain, "sender.example.com");
    assert_eq!(
        reports.reports.lock().unwrap().as_slice(),
        ["sender.example.com"]
    );

    // Bad base64 → validation error.
    assert!(ingestor.ingest_b64("!!!not-base64!!!").await.is_err());
}

#[tokio::test]
async fn db_error_sink_records_to_repository() {
    let repo = Arc::new(FakeWorkerErrors::default());
    let sink = DbErrorSink::new(repo.clone());
    sink.record("log-stream", "boom").await;
    let records = repo.records.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].0, "log-stream");
}
