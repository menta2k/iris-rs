//! T099 — operations workers: service-control executes + audits commands;
//! acme-renewer renews expiring certs; retention planning emits SQL.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{Duration, Utc};
use iris_acme::{CertificateManager, IssuedCertificate, StubCertManager};
use iris_core::entity::{AcmeCertificate, RetentionPolicy};
use iris_core::{
    AcmeRepository, AuditRepository, DomainError, DomainResult, NewAuditEntry, RetentionRepository,
};
use iris_mta::{ApplyOutcome, MtaAdapter, MtaCommand};
use iris_workers::{AcmeRenewer, RetentionRunner, ServiceController};
use uuid::Uuid;

// ---- service-control ----

#[derive(Default)]
struct RecordingMta {
    commands: Mutex<Vec<MtaCommand>>,
}
#[async_trait]
impl MtaAdapter for RecordingMta {
    async fn apply_config(
        &self,
        _: &iris_core::RenderedPolicy,
        _: bool,
    ) -> DomainResult<ApplyOutcome> {
        Err(DomainError::internal("unused"))
    }
    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        self.commands.lock().unwrap().push(command.clone());
        Ok(format!("executed {command:?}"))
    }
}

#[derive(Default)]
struct RecordingAudit {
    entries: Mutex<Vec<String>>,
}
#[async_trait]
impl AuditRepository for RecordingAudit {
    async fn record(&self, entry: NewAuditEntry) -> DomainResult<()> {
        self.entries.lock().unwrap().push(entry.action);
        Ok(())
    }
    async fn list(
        &self,
        _: iris_core::Pagination,
    ) -> DomainResult<iris_core::Page<iris_core::AuditRecord>> {
        Err(DomainError::internal("unused"))
    }
}

#[tokio::test]
async fn service_controller_executes_and_audits() {
    let mta = Arc::new(RecordingMta::default());
    let audit = Arc::new(RecordingAudit::default());
    let controller = ServiceController::new(mta.clone(), audit.clone());

    controller
        .handle(&serde_json::json!({ "command": "suspend_queue", "queue": "q1" }))
        .await
        .unwrap();
    controller
        .handle(&serde_json::json!({ "command": "restart_service" }))
        .await
        .unwrap();
    assert!(controller
        .handle(&serde_json::json!({ "command": "nope" }))
        .await
        .is_err());

    assert_eq!(mta.commands.lock().unwrap().len(), 2);
    let actions = audit.entries.lock().unwrap();
    assert!(actions.iter().any(|a| a == "service-control:suspend_queue"));
    assert!(actions
        .iter()
        .any(|a| a == "service-control:restart_service"));
}

// ---- acme-renewer ----

struct FakeAcme {
    certs: Mutex<Vec<AcmeCertificate>>,
    issued: Mutex<Vec<String>>,
}
#[async_trait]
impl AcmeRepository for FakeAcme {
    async fn list(&self) -> DomainResult<Vec<AcmeCertificate>> {
        Ok(self.certs.lock().unwrap().clone())
    }
    async fn request(&self, _: &str) -> DomainResult<AcmeCertificate> {
        Err(DomainError::internal("x"))
    }
    async fn delete(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn record_issued(
        &self,
        domain: &str,
        expires_at: chrono::DateTime<Utc>,
    ) -> DomainResult<()> {
        self.issued.lock().unwrap().push(domain.to_string());
        let mut certs = self.certs.lock().unwrap();
        if let Some(c) = certs.iter_mut().find(|c| c.domain == domain) {
            c.status = "active".into();
            c.expires_at = Some(expires_at);
        }
        Ok(())
    }
    async fn expiring_before(
        &self,
        before: chrono::DateTime<Utc>,
    ) -> DomainResult<Vec<AcmeCertificate>> {
        Ok(self
            .certs
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.status == "active" && c.expires_at.is_some_and(|e| e < before))
            .cloned()
            .collect())
    }
}

#[tokio::test]
async fn acme_renewer_renews_expiring() {
    let soon = Utc::now() + Duration::days(5);
    let later = Utc::now() + Duration::days(60);
    let repo = Arc::new(FakeAcme {
        certs: Mutex::new(vec![
            AcmeCertificate {
                id: Uuid::new_v4(),
                domain: "a.example".into(),
                status: "active".into(),
                expires_at: Some(soon),
            },
            AcmeCertificate {
                id: Uuid::new_v4(),
                domain: "b.example".into(),
                status: "active".into(),
                expires_at: Some(later),
            },
        ]),
        issued: Mutex::new(vec![]),
    });
    let renewer = AcmeRenewer::new(repo.clone(), Arc::new(StubCertManager::default()), 30);
    let renewed = renewer.renew_due().await.unwrap();
    assert_eq!(
        renewed, 1,
        "only the cert expiring within 30 days is renewed"
    );
    assert_eq!(repo.issued.lock().unwrap().as_slice(), ["a.example"]);
}

#[tokio::test]
async fn stub_cert_manager_issues() {
    let issued: IssuedCertificate = StubCertManager::default().issue("x.example").await.unwrap();
    assert_eq!(issued.domain, "x.example");
}

// ---- retention planning ----

struct FakeRetention {
    policies: Vec<RetentionPolicy>,
}
#[async_trait]
impl RetentionRepository for FakeRetention {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        Ok(self.policies.clone())
    }
    async fn upsert(&self, _: &str, _: i32, _: i32) -> DomainResult<RetentionPolicy> {
        Err(DomainError::internal("x"))
    }
}

#[tokio::test]
async fn retention_runner_plans_statements() {
    let repo = Arc::new(FakeRetention {
        policies: vec![RetentionPolicy {
            id: Uuid::new_v4(),
            table_name: "mail_records".into(),
            compress_after_days: 7,
            drop_after_days: 90,
        }],
    });
    let stmts = RetentionRunner::new(repo).plan().await.unwrap();
    assert_eq!(stmts.len(), 2);
    assert!(stmts[0].contains("add_compression_policy('mail_records', INTERVAL '7 days')"));
    assert!(stmts[1].contains("add_retention_policy('mail_records', INTERVAL '90 days')"));
}
