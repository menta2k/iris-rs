//! DMARC aggregate reports arrive as mail on a bounce address: they are kept as
//! reports, and a bounce stays a bounce.

use std::io::Write;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::entity::GlobalSettings;
use iris_core::model::{Page, Search};
use iris_core::{
    DmarcReport, DmarcRepository, DomainError, DomainResult, IngestEffect, IngestOutcome,
    IngestRepository, NewDsn, NewMailRecord,
};
use iris_testkit::FakeSettings;
use iris_workers::{DsnIngestor, SettingsProvider};

#[derive(Default)]
struct Bounces {
    stored: Mutex<Vec<NewDsn>>,
}

#[async_trait]
impl IngestRepository for Bounces {
    async fn message_recipient(&self, _: &str) -> DomainResult<Option<String>> {
        Ok(None)
    }
    async fn ingest_mail(&self, _: NewMailRecord, _: IngestEffect) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_event(&self, _: NewMailRecord, _: &str) -> DomainResult<bool> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_attempt(
        &self,
        _: NewMailRecord,
        _: &str,
        _: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_dsn(&self, dsn: NewDsn, _: IngestEffect) -> DomainResult<IngestOutcome> {
        self.stored.lock().unwrap().push(dsn);
        Ok(IngestOutcome {
            inserted: true,
            suppressed: false,
        })
    }
}

#[derive(Default)]
struct Reports {
    stored: Mutex<Vec<DmarcReport>>,
    down: bool,
}

#[async_trait]
impl DmarcRepository for Reports {
    async fn upsert_report(&self, report: &DmarcReport) -> DomainResult<()> {
        if self.down {
            return Err(DomainError::dependency("database is away"));
        }
        self.stored.lock().unwrap().push(report.clone());
        Ok(())
    }
    async fn search_reports_in_domain(
        &self,
        _: Search,
        _: Option<&str>,
    ) -> DomainResult<Page<DmarcReport>> {
        Err(DomainError::internal("not used"))
    }
    async fn domains(&self) -> DomainResult<Vec<(String, i64)>> {
        Ok(vec![])
    }
}

const XML: &str = "<feedback><report_metadata><org_name>mail.example</org_name>\
<report_id>rid-7</report_id></report_metadata><policy_published><domain>example.com</domain>\
</policy_published><record><row><source_ip>192.0.2.4</source_ip><count>5</count>\
<policy_evaluated><disposition>none</disposition><dkim>pass</dkim><spf>fail</spf>\
</policy_evaluated></row></record></feedback>";

fn report_mail(xml: &str) -> String {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(xml.as_bytes()).unwrap();
    format!(
        "From: reports@mail.example\r\nTo: dmarc@bounce.example.com\r\n\
Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nReport.\r\n\
--b\r\nContent-Type: application/gzip\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--b--\r\n",
        B64.encode(e.finish().unwrap())
    )
}

const TO: Option<&str> = Some("dmarc@bounce.example.com");

fn ingestor(bounces: &Arc<Bounces>, reports: &Arc<Reports>) -> DsnIngestor {
    let settings = Arc::new(SettingsProvider::new(Arc::new(FakeSettings::new(
        GlobalSettings::default(),
    ))));
    DsnIngestor::new(bounces.clone(), settings).with_dmarc_reports(reports.clone())
}

#[tokio::test]
async fn a_report_mail_becomes_a_report_and_not_a_bounce() {
    let (bounces, reports) = (Arc::new(Bounces::default()), Arc::new(Reports::default()));
    let handled = ingestor(&bounces, &reports)
        .ingest(TO, &report_mail(XML), Some("1-0"))
        .await
        .unwrap();

    assert_eq!(handled.classification, "dmarc-report");
    assert!(bounces.stored.lock().unwrap().is_empty());
    let stored = reports.stored.lock().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].report_id.as_deref(), Some("rid-7"));
    assert_eq!(stored[0].domain.as_deref(), Some("example.com"));
    assert_eq!(stored[0].records.len(), 1);
    assert_eq!(stored[0].records[0].count, 5);
}

#[tokio::test]
async fn a_bounce_stays_a_bounce() {
    let (bounces, reports) = (Arc::new(Bounces::default()), Arc::new(Reports::default()));
    let raw = "Final-Recipient: rfc822; a@dest.example\r\nStatus: 4.2.2\r\n";
    ingestor(&bounces, &reports)
        .ingest(TO, raw, Some("1-0"))
        .await
        .unwrap();

    assert_eq!(bounces.stored.lock().unwrap().len(), 1);
    assert!(reports.stored.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_report_without_id_or_domain_is_not_stored_as_one() {
    let (bounces, reports) = (Arc::new(Bounces::default()), Arc::new(Reports::default()));
    let xml = "<feedback><report_metadata><org_name>x</org_name></report_metadata></feedback>";
    ingestor(&bounces, &reports)
        .ingest(TO, &report_mail(xml), Some("1-0"))
        .await
        .unwrap();

    assert!(reports.stored.lock().unwrap().is_empty());
    assert_eq!(bounces.stored.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_report_is_tried_again_while_the_database_is_away() {
    let bounces = Arc::new(Bounces::default());
    let reports = Arc::new(Reports {
        down: true,
        ..Reports::default()
    });
    let result = ingestor(&bounces, &reports)
        .ingest(TO, &report_mail(XML), Some("1-0"))
        .await;

    assert!(result.is_err(), "the entry must stay pending");
    assert!(bounces.stored.lock().unwrap().is_empty());
}

#[tokio::test]
async fn without_a_report_store_everything_is_a_bounce_as_before() {
    let bounces = Arc::new(Bounces::default());
    let settings = Arc::new(SettingsProvider::new(Arc::new(FakeSettings::new(
        GlobalSettings::default(),
    ))));
    let plain = DsnIngestor::new(bounces.clone(), settings);
    plain
        .ingest(TO, &report_mail(XML), Some("1-0"))
        .await
        .unwrap();
    assert_eq!(bounces.stored.lock().unwrap().len(), 1);
}

// ---- complaints (feedback loops) that arrive by mail ----

use iris_core::{
    FeedbackLoop, FeedbackReport, FeedbackRepository, NewFeedbackReport, NewSuppression,
    SuppressionRepository, VerpKey,
};
use iris_workers::{FblIngestor, ReturnAddressKeys};

#[derive(Default)]
struct Complaints {
    stored: Mutex<Vec<NewFeedbackReport>>,
}

#[async_trait]
impl FeedbackRepository for Complaints {
    async fn list_loops(&self) -> DomainResult<Vec<FeedbackLoop>> {
        Ok(vec![])
    }
    async fn upsert_loop(&self, _: &str, _: &str, _: bool) -> DomainResult<FeedbackLoop> {
        Err(DomainError::internal("not used"))
    }
    async fn verify_loop(&self, _: uuid::Uuid) -> DomainResult<FeedbackLoop> {
        Err(DomainError::internal("not used"))
    }
    async fn record_report(&self, report: NewFeedbackReport) -> DomainResult<()> {
        self.stored.lock().unwrap().push(report);
        Ok(())
    }
    async fn search_reports(&self, _: Search) -> DomainResult<Page<FeedbackReport>> {
        Err(DomainError::internal("not used"))
    }
}

#[derive(Default)]
struct Suppressed {
    addresses: Mutex<Vec<String>>,
}

const SECRET: &str = "complaint-secret";
const SENT_TO: &str = "reader@dest.example";

/// Mail Logs know one message, `m-1`, sent to [`SENT_TO`].
struct Sent;

#[async_trait]
impl IngestRepository for Sent {
    async fn message_recipient(&self, id: &str) -> DomainResult<Option<String>> {
        Ok((id == "m-1").then(|| SENT_TO.to_string()))
    }
    async fn ingest_mail(&self, _: NewMailRecord, _: IngestEffect) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_event(&self, _: NewMailRecord, _: &str) -> DomainResult<bool> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_attempt(
        &self,
        _: NewMailRecord,
        _: &str,
        _: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_dsn(&self, _: NewDsn, _: IngestEffect) -> DomainResult<IngestOutcome> {
        panic!("a complaint must not be stored as a bounce");
    }
}

fn complaint(return_path: &str, claims: &str) -> String {
    format!(
        "Content-Type: multipart/report; report-type=feedback-report; boundary=\"x\"\r\n\r\n--x\r\n\
Content-Type: message/feedback-report\r\n\r\nFeedback-Type: abuse\r\nUser-Agent: Example/1\r\n\
Original-Rcpt-To: <{claims}>\r\n--x\r\nContent-Type: message/rfc822\r\n\r\n\
Return-Path: <{return_path}>\r\nSubject: hi\r\n--x--\r\n"
    )
}

fn complaint_ingestor(store: &Arc<Complaints>, list: &Arc<Suppressed>) -> DsnIngestor {
    let settings = Arc::new(SettingsProvider::new(Arc::new(FakeSettings::new(
        GlobalSettings::default(),
    ))));
    let keys = ReturnAddressKeys::configured(Some(VerpKey::new(SECRET, 16)));
    let fbl = FblIngestor::new(store.clone(), list.clone(), settings.clone());
    DsnIngestor::new(Arc::new(Sent), settings)
        .with_keys(keys)
        .with_complaints(fbl)
}

const FBL_TO: Option<&str> = Some("fbl@bounce.example.com");

#[tokio::test]
async fn a_complaint_about_a_message_sent_here_suppresses_its_recipient() {
    let (store, list) = (
        Arc::new(Complaints::default()),
        Arc::new(Suppressed::default()),
    );
    let signed =
        iris_core::encode_verp_return_path("m-1", SECRET.as_bytes(), "bounce.example.com", 16);
    let raw = complaint(&signed, "somebody.else@dest.example");
    let out = complaint_ingestor(&store, &list)
        .ingest(FBL_TO, &raw, None)
        .await
        .unwrap();

    assert_eq!(out.classification, "complaint");
    let stored = store.stored.lock().unwrap();
    assert_eq!(stored.len(), 1);
    assert!(stored[0].verified);
    assert_eq!(stored[0].message_id.as_deref(), Some("m-1"));
    // The recipient of the message, not whom the complaint claims.
    assert_eq!(stored[0].original_rcpt.as_deref(), Some(SENT_TO));
    assert_eq!(*list.addresses.lock().unwrap(), vec![SENT_TO.to_string()]);
}

#[tokio::test]
async fn a_complaint_that_proves_nothing_is_recorded_and_suppresses_nobody() {
    let forged =
        iris_core::encode_verp_return_path("m-1", b"another-secret", "bounce.example.com", 16);
    let unknown =
        iris_core::encode_verp_return_path("m-9", SECRET.as_bytes(), "bounce.example.com", 16);
    for return_path in [
        forged.as_str(),
        unknown.as_str(),
        "someone@elsewhere.example",
    ] {
        let (store, list) = (
            Arc::new(Complaints::default()),
            Arc::new(Suppressed::default()),
        );
        let raw = complaint(return_path, "victim@dest.example");
        complaint_ingestor(&store, &list)
            .ingest(FBL_TO, &raw, None)
            .await
            .unwrap();

        let stored = store.stored.lock().unwrap();
        assert_eq!(stored.len(), 1, "{return_path}");
        assert!(!stored[0].verified, "{return_path}");
        assert_eq!(
            stored[0].original_rcpt.as_deref(),
            Some("victim@dest.example")
        );
        assert!(list.addresses.lock().unwrap().is_empty(), "{return_path}");
    }
}

#[tokio::test]
async fn mail_to_a_return_address_of_ours_is_always_a_bounce() {
    let (bounces, reports) = (Arc::new(Bounces::default()), Arc::new(Reports::default()));
    let to = Some("b+0123456789abcdef.m-1@bounce.example.com");
    ingestor(&bounces, &reports)
        .ingest(to, &report_mail(XML), None)
        .await
        .unwrap();

    assert_eq!(bounces.stored.lock().unwrap().len(), 1);
    assert!(reports.stored.lock().unwrap().is_empty());
}

#[tokio::test]
async fn long_fields_of_a_report_are_cut() {
    let (bounces, reports) = (Arc::new(Bounces::default()), Arc::new(Reports::default()));
    let xml = XML.replace("mail.example", &"é".repeat(5_000));
    ingestor(&bounces, &reports)
        .ingest(TO, &report_mail(&xml), None)
        .await
        .unwrap();

    let stored = reports.stored.lock().unwrap();
    assert_eq!(stored[0].org_name.as_ref().unwrap().chars().count(), 255);
}

#[async_trait]
impl SuppressionRepository for Suppressed {
    async fn upsert(&self, new: NewSuppression) -> DomainResult<iris_core::SuppressionEntry> {
        self.addresses.lock().unwrap().push(new.address.clone());
        Ok(iris_core::SuppressionEntry {
            id: uuid::Uuid::new_v4(),
            address: new.address,
            mailclass: new.mailclass,
            reason: new.reason,
            source: new.source,
            expires_at: None,
            created_at: chrono::Utc::now(),
        })
    }
    async fn list(
        &self,
        _: iris_core::model::Pagination,
    ) -> DomainResult<Page<iris_core::SuppressionEntry>> {
        Err(DomainError::internal("not used"))
    }
    async fn delete(&self, _: uuid::Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn is_suppressed(&self, _: &str) -> DomainResult<bool> {
        Ok(false)
    }
}
