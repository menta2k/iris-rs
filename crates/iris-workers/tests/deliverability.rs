//! T072 — DMARC (gzip parse) and FBL provenance-gated suppression, all against in-memory fakes.

use std::io::Write;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::entity::{DmarcReport, FeedbackLoop, FeedbackReport, SuppressionEntry};
use iris_core::model::{Page, Pagination};
use iris_core::{
    DmarcRepository, DomainError, DomainResult, FeedbackRepository, NewFeedbackReport,
    NewSuppression, SuppressionRepository, VerpKey,
};
use iris_workers::{DmarcIngestor, FblIngestor, ReturnAddressKeys, SettingsProvider};
use uuid::Uuid;

// ---- fakes ----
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
    message_ids: Mutex<Vec<Option<String>>>,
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
    async fn search_reports(
        &self,
        _: iris_core::model::Search,
    ) -> DomainResult<Page<FeedbackReport>> {
        Err(DomainError::internal("x"))
    }
    async fn record_report(&self, r: NewFeedbackReport) -> DomainResult<()> {
        self.message_ids.lock().unwrap().push(r.message_id);
        self.reports
            .lock()
            .unwrap()
            .push((r.original_rcpt, r.verified));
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

// ---- tests ----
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

fn settings(fbl_require_verification: bool) -> Arc<SettingsProvider> {
    let current = iris_core::entity::GlobalSettings {
        fbl_require_verification,
        ..Default::default()
    };
    let store = iris_testkit::FakeSettings::new(current);
    Arc::new(SettingsProvider::new(Arc::new(store)))
}

/// A complaint whose domain has no feedback loop comes from nobody we know.
#[tokio::test]
async fn unknown_complaint_sources_follow_the_global_setting() {
    for (required, suppressed) in [(true, false), (false, true)] {
        let fb = Arc::new(FakeFeedback {
            loops: vec![],
            reports: Mutex::new(vec![]),
            message_ids: Mutex::default(),
        });
        let sup = Arc::new(FakeSuppressions::default());
        let out = FblIngestor::new(fb.clone(), sup, settings(required))
            .ingest("Feedback-Type: abuse\nOriginal-Rcpt-To: a@example.com\n")
            .await
            .unwrap();
        assert_eq!(out.suppressed, suppressed, "required: {required}");
        assert_eq!(out.withheld_unverified, !suppressed);
        assert_eq!(fb.reports.lock().unwrap().len(), 1, "always recorded");
    }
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
        message_ids: Mutex::default(),
    });
    let sup = Arc::new(FakeSuppressions::default());
    let ing = FblIngestor::new(fb.clone(), sup.clone(), settings(true));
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
        message_ids: Mutex::default(),
    });
    let sup2 = Arc::new(FakeSuppressions::default());
    let ing2 = FblIngestor::new(fb2.clone(), sup2.clone(), settings(true));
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

/// Only a signed return address tells which message a complaint is about.
#[tokio::test]
async fn a_complaint_is_linked_to_its_message_by_signature() {
    let fb = Arc::new(FakeFeedback {
        loops: vec![],
        reports: Mutex::default(),
        message_ids: Mutex::default(),
    });
    let ingestor = FblIngestor::new(
        fb.clone(),
        Arc::new(FakeSuppressions::default()),
        settings(true),
    )
    .with_keys(ReturnAddressKeys::configured(Some(VerpKey::new(
        "secret", 16,
    ))));
    let genuine = iris_core::encode_verp_return_path("m-1", b"secret", "bounce.test", 16);
    let forged = iris_core::encode_verp_return_path("m-1", b"other", "bounce.test", 16);
    for from in [&genuine, &forged] {
        let raw = format!("Feedback-Type: abuse\nOriginal-Mail-From: <{from}>\n");
        ingestor.ingest(&raw).await.unwrap();
    }
    assert_eq!(
        *fb.message_ids.lock().unwrap(),
        [Some("m-1".to_string()), None]
    );
}
