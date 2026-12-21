//! T072 — DSN (VERP decode + classify + auto-suppress), DMARC (gzip parse),
//! and FBL provenance-gated suppression, all against in-memory fakes.

use std::io::Write;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::entity::{
    BounceRule, DmarcReport, DsnMessage, FeedbackLoop, FeedbackReport, SuppressionEntry,
};
use iris_core::model::{Page, Pagination};
use iris_core::{
    BounceRuleRepository, DmarcRepository, DomainError, DomainResult, FeedbackRepository,
    NewSuppression, SuppressionRepository,
};
use iris_workers::{DmarcIngestor, DsnIngestor, FblIngestor};
use uuid::Uuid;

// ---- fakes ----
#[derive(Default)]
struct FakeBounces {
    dsns: Mutex<Vec<(Option<String>, Option<String>)>>, // (recipient, classification)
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
        _verp: Option<&str>,
        recipient: Option<&str>,
        classification: Option<&str>,
        _diag: Option<&str>,
        _raw: &str,
    ) -> DomainResult<()> {
        self.dsns.lock().unwrap().push((
            recipient.map(str::to_string),
            classification.map(str::to_string),
        ));
        Ok(())
    }
}

#[derive(Default)]
struct FakeSuppressions {
    entries: Mutex<Vec<String>>,
}
#[async_trait]
impl SuppressionRepository for FakeSuppressions {
    async fn upsert(&self, n: NewSuppression) -> DomainResult<SuppressionEntry> {
        self.entries.lock().unwrap().push(n.address.clone());
        Ok(SuppressionEntry {
            id: Uuid::new_v4(),
            address: n.address,
            mailclass: n.mailclass,
            reason: n.reason,
            source: n.source,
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
    async fn is_suppressed(&self, address: &str) -> DomainResult<bool> {
        Ok(self.entries.lock().unwrap().iter().any(|a| a == address))
    }
}

struct FakeFeedback {
    loops: Vec<FeedbackLoop>,
    reports: Mutex<Vec<(Option<String>, bool)>>, // (rcpt, verified)
}
#[async_trait]
impl FeedbackRepository for FakeFeedback {
    async fn list_loops(&self) -> DomainResult<Vec<FeedbackLoop>> {
        Ok(self.loops.clone())
    }
    async fn upsert_loop(&self, _: &str, _: &str, _: bool) -> DomainResult<FeedbackLoop> {
        Err(DomainError::internal("x"))
    }
    async fn verify_loop(&self, _: Uuid) -> DomainResult<FeedbackLoop> {
        Err(DomainError::internal("x"))
    }
    async fn list_reports(&self, _: Pagination) -> DomainResult<Page<FeedbackReport>> {
        Err(DomainError::internal("x"))
    }
    async fn record_report(
        &self,
        _ft: Option<&str>,
        rcpt: Option<&str>,
        _ua: Option<&str>,
        verified: bool,
        _raw: &str,
    ) -> DomainResult<()> {
        self.reports
            .lock()
            .unwrap()
            .push((rcpt.map(str::to_string), verified));
        Ok(())
    }
}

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

// ---- tests ----
#[tokio::test]
async fn dsn_decodes_verp_classifies_and_suppresses() {
    let bounces = Arc::new(FakeBounces::default());
    let sup = Arc::new(FakeSuppressions::default());
    let ing = DsnIngestor::new(bounces.clone(), sup.clone(), true);

    let out = ing
        .ingest(
            Some("bounce+joe=example.com@mail.sender.com"),
            "550 5.1.1 user unknown",
        )
        .await
        .unwrap();

    assert_eq!(out.recipient.as_deref(), Some("joe@example.com"));
    assert_eq!(out.classification, "BadMailbox");
    assert!(out.suppressed);
    assert_eq!(
        sup.entries.lock().unwrap().as_slice(),
        &["joe@example.com".to_string()]
    );
    assert_eq!(bounces.dsns.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn dsn_transient_is_not_suppressed() {
    let bounces = Arc::new(FakeBounces::default());
    let sup = Arc::new(FakeSuppressions::default());
    let ing = DsnIngestor::new(bounces, sup.clone(), true);
    let out = ing
        .ingest(Some("b+a=x.com@s.com"), "451 4.7.1 greylisted")
        .await
        .unwrap();
    assert_eq!(out.classification, "Transient");
    assert!(!out.suppressed);
    assert!(sup.entries.lock().unwrap().is_empty());
}

#[tokio::test]
async fn dmarc_worker_parses_gzip_aggregate() {
    let repo = Arc::new(FakeDmarc::default());
    let ing = DmarcIngestor::new(repo.clone());

    let xml = r#"<feedback><report_metadata><org_name>mail.example</org_name><report_id>rid-1</report_id></report_metadata><policy_published><domain>example.com</domain></policy_published><record><row><source_ip>1.2.3.4</source_ip><count>3</count><policy_evaluated><disposition>none</disposition><dkim>pass</dkim><spf>pass</spf></policy_evaluated></row></record></feedback>"#;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(xml.as_bytes()).unwrap();
    let gz = enc.finish().unwrap();

    let domain = ing.ingest_b64(&B64.encode(gz)).await.unwrap();
    assert_eq!(domain, "example.com");
    let stored = repo.stored.lock().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].report_id.as_deref(), Some("rid-1"));
    assert_eq!(stored[0].records[0].count, 3);
}

#[tokio::test]
async fn fbl_suppresses_only_when_verified() {
    // Gated-and-verified loop → suppress.
    let fb = Arc::new(FakeFeedback {
        loops: vec![FeedbackLoop {
            id: Uuid::new_v4(),
            domain: "example.com".into(),
            endpoint: String::new(),
            require_verification: true,
            verified: true,
        }],
        reports: Mutex::new(vec![]),
    });
    let sup = Arc::new(FakeSuppressions::default());
    let ing = FblIngestor::new(fb.clone(), sup.clone());
    let out = ing
        .ingest("Feedback-Type: abuse\nOriginal-Rcpt-To: a@example.com\n")
        .await
        .unwrap();
    assert!(out.suppressed);
    assert!(!out.withheld_unverified);

    // Gated-but-unverified loop → withhold.
    let fb2 = Arc::new(FakeFeedback {
        loops: vec![FeedbackLoop {
            id: Uuid::new_v4(),
            domain: "example.com".into(),
            endpoint: String::new(),
            require_verification: true,
            verified: false,
        }],
        reports: Mutex::new(vec![]),
    });
    let sup2 = Arc::new(FakeSuppressions::default());
    let ing2 = FblIngestor::new(fb2.clone(), sup2.clone());
    let out2 = ing2
        .ingest("Feedback-Type: abuse\nOriginal-Rcpt-To: b@example.com\n")
        .await
        .unwrap();
    assert!(!out2.suppressed);
    assert!(out2.withheld_unverified);
    assert!(sup2.entries.lock().unwrap().is_empty());
    // but the report is still captured (unverified)
    assert!(!fb2.reports.lock().unwrap()[0].1);
}
