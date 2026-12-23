//! Additional ingestor coverage (T123): DSN classification + auto-suppression,
//! DMARC gzip/base64 round-trip, and the DB error sink — all with in-memory
//! fakes so the pure ingestion logic is exercised without live infrastructure.

use std::io::Write;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use flate2::write::GzEncoder;
use flate2::Compression;
use iris_core::entity::{BounceRule, DmarcReport, DsnMessage, SuppressionEntry, WorkerError};
use iris_core::model::{Page, Pagination};
use iris_core::{
    BounceRuleRepository, DmarcRepository, DomainError, DomainResult, NewSuppression,
    SuppressionRepository, WorkerErrorRepository,
};
use iris_workers::dmarc::DmarcIngestor;
use iris_workers::dsn::DsnIngestor;
use iris_workers::errlog::DbErrorSink;
use iris_workers::WorkerErrorSink;
use serde_json::Value;
use uuid::Uuid;

// ---- fakes ----

#[derive(Default)]
struct FakeBounces {
    dsns: Mutex<Vec<(Option<String>, String)>>,
}
#[async_trait]
impl BounceRuleRepository for FakeBounces {
    async fn list(&self) -> DomainResult<Vec<BounceRule>> {
        Ok(vec![])
    }
    async fn create(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: i32,
        _: Option<i32>,
    ) -> DomainResult<BounceRule> {
        Err(DomainError::internal("x"))
    }
    async fn set_enabled(&self, _: Uuid, _: bool) -> DomainResult<BounceRule> {
        Err(DomainError::internal("x"))
    }
    async fn reset_defaults(&self) -> DomainResult<usize> {
        Ok(0)
    }
    async fn list_dsn(&self, _: Pagination) -> DomainResult<Page<DsnMessage>> {
        Err(DomainError::internal("x"))
    }
    async fn record_dsn(
        &self,
        _: Option<&str>,
        recipient: Option<&str>,
        classification: Option<&str>,
        _: Option<&str>,
        _: &str,
    ) -> DomainResult<()> {
        self.dsns.lock().unwrap().push((
            recipient.map(str::to_string),
            classification.unwrap_or_default().to_string(),
        ));
        Ok(())
    }
}

#[derive(Default)]
struct FakeSuppressions {
    added: Mutex<Vec<String>>,
}
#[async_trait]
impl SuppressionRepository for FakeSuppressions {
    async fn upsert(&self, new: NewSuppression) -> DomainResult<SuppressionEntry> {
        self.added.lock().unwrap().push(new.address.clone());
        Err(DomainError::internal("unused-return"))
    }
    async fn list(&self, _: Pagination) -> DomainResult<Page<SuppressionEntry>> {
        Err(DomainError::internal("x"))
    }
    async fn delete(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn is_suppressed(&self, _: &str) -> DomainResult<bool> {
        Ok(false)
    }
}

// A suppressions fake whose upsert succeeds (so DsnIngestor can record it).
#[derive(Default)]
struct OkSuppressions {
    added: Mutex<Vec<String>>,
}
#[async_trait]
impl SuppressionRepository for OkSuppressions {
    async fn upsert(&self, new: NewSuppression) -> DomainResult<SuppressionEntry> {
        self.added.lock().unwrap().push(new.address.clone());
        Ok(SuppressionEntry {
            id: Uuid::new_v4(),
            address: new.address,
            mailclass: new.mailclass,
            reason: new.reason,
            source: new.source,
            expires_at: None,
            created_at: chrono::Utc::now(),
        })
    }
    async fn list(&self, _: Pagination) -> DomainResult<Page<SuppressionEntry>> {
        Err(DomainError::internal("x"))
    }
    async fn delete(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn is_suppressed(&self, _: &str) -> DomainResult<bool> {
        Ok(false)
    }
}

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
    async fn list_reports(&self, _: Pagination) -> DomainResult<Page<DmarcReport>> {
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
    async fn list(&self, _: Pagination) -> DomainResult<Page<WorkerError>> {
        Err(DomainError::internal("x"))
    }
}

// ---- tests ----

#[tokio::test]
async fn dsn_ingestor_classifies_and_auto_suppresses_hard_bounce() {
    let bounces = Arc::new(FakeBounces::default());
    let supp = Arc::new(OkSuppressions::default());
    let ingestor = DsnIngestor::new(bounces.clone(), supp.clone(), true);

    // A 5.1.1 (bad mailbox) DSN with a decodable VERP return-path.
    let raw = "Status: 5.1.1\r\nDiagnostic-Code: smtp; 550 5.1.1 user unknown\r\n";
    let verp = "bounce+user=example.com@mta.example.net";
    let outcome = ingestor.ingest(Some(verp), raw).await.unwrap();

    assert_ne!(outcome.classification, "Unknown");
    assert_eq!(bounces.dsns.lock().unwrap().len(), 1);
    // Hard bounce → auto-suppressed.
    assert!(outcome.suppressed);
    assert_eq!(supp.added.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn dsn_ingestor_without_auto_suppress_does_not_suppress() {
    let bounces = Arc::new(FakeBounces::default());
    let supp = Arc::new(FakeSuppressions::default());
    let ingestor = DsnIngestor::new(bounces, supp.clone(), false);
    let outcome = ingestor
        .ingest(Some("b+x=example.com@mta.net"), "Status: 5.1.1\r\n")
        .await
        .unwrap();
    assert!(!outcome.suppressed);
    assert!(supp.added.lock().unwrap().is_empty());
}

// ---- 004 US1: HMAC VERP correlation ----

const VERP_SECRET: &[u8] = b"test-dsn-verp-secret";

#[tokio::test]
async fn dsn_ingestor_verp_authentic_bounce_suppresses_recipient_from_body() {
    let bounces = Arc::new(FakeBounces::default());
    let supp = Arc::new(OkSuppressions::default());
    let ingestor = DsnIngestor::new(bounces.clone(), supp.clone(), true)
        .with_verp_secret(
            std::str::from_utf8(VERP_SECRET).unwrap(),
            iris_core::VERP_DEFAULT_HMAC_LEN,
        );

    // A genuine VERP return-path for message "msg-abc"; the failed recipient is
    // recovered from the DSN body, not the return-path.
    let return_path = iris_core::encode_verp_return_path(
        "msg-abc",
        VERP_SECRET,
        "bounce.example.com",
        iris_core::VERP_DEFAULT_HMAC_LEN,
    );
    let raw = "Final-Recipient: rfc822; victim@dest.example\r\n\
               Status: 5.1.1\r\nDiagnostic-Code: smtp; 550 5.1.1 user unknown\r\n";

    let outcome = ingestor.ingest(Some(&return_path), raw).await.unwrap();
    assert_eq!(outcome.recipient.as_deref(), Some("victim@dest.example"));
    assert!(outcome.suppressed, "authentic hard bounce must suppress");
    assert_eq!(supp.added.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn dsn_ingestor_forged_verp_never_suppresses() {
    // SC-002: a forged/tampered return-path must not cause a suppression.
    let bounces = Arc::new(FakeBounces::default());
    let supp = Arc::new(OkSuppressions::default());
    let ingestor = DsnIngestor::new(bounces.clone(), supp.clone(), true)
        .with_verp_secret(
            std::str::from_utf8(VERP_SECRET).unwrap(),
            iris_core::VERP_DEFAULT_HMAC_LEN,
        );

    // Correct shape, bogus authenticator → verification fails.
    let forged = "b+00000000000000ff.msg-abc@bounce.example.com";
    let raw = "Final-Recipient: rfc822; victim@dest.example\r\nStatus: 5.1.1\r\n";

    let outcome = ingestor.ingest(Some(forged), raw).await.unwrap();
    assert!(!outcome.suppressed, "forged VERP must not suppress (SC-002)");
    assert!(supp.added.lock().unwrap().is_empty());
    // It is still recorded (for audit), just never trusted to suppress.
    assert_eq!(bounces.dsns.lock().unwrap().len(), 1);
}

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
