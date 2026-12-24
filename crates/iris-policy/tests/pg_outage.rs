//! T034 [US4] — a config publish whose Postgres write fails (PG offline) is
//! refused with a dependency error (→ 503) and NEVER touches kumod: the
//! config_state write is a hard precondition (FR-006/007). The publish path has
//! no MTA reference at all, so this also proves the mail plane is untouched.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::*;
use iris_core::repo::*;
use iris_core::{
    AppliedConfig, AuditRecord, DomainError, DomainResult, NewAuditEntry, Page, Pagination,
    PublishedConfig, RenderedPolicy,
};
use iris_mta::{ApplyOutcome, MtaAdapter, MtaCommand};
use iris_policy::PolicyService;
use uuid::Uuid;

// A ConfigStateRepository whose publish ALWAYS fails as if Postgres is down.
#[derive(Default)]
struct PgDownConfigState;
#[async_trait]
impl ConfigStateRepository for PgDownConfigState {
    async fn get(&self) -> DomainResult<AppliedConfig> {
        Ok(AppliedConfig::default())
    }
    async fn set(&self, _: &str, _: &str, _: &str, _: &str) -> DomainResult<()> {
        Err(DomainError::dependency("database: connection refused"))
    }
    async fn publish(&self, _: &PublishedConfig<'_>) -> DomainResult<()> {
        Err(DomainError::dependency("database: connection refused"))
    }
}

// Records whether the MTA was ever asked to install (it must NOT be).
#[derive(Default)]
struct RecordingMta {
    installs: Mutex<usize>,
}
#[async_trait]
impl MtaAdapter for RecordingMta {
    async fn apply_config(&self, _: &RenderedPolicy, _: bool) -> DomainResult<ApplyOutcome> {
        *self.installs.lock().unwrap() += 1;
        Ok(ApplyOutcome {
            applied_path: "x".into(),
            restarted: false,
            manual_restart_required: false,
            summary: "x".into(),
        })
    }
    async fn execute(&self, _: MtaCommand) -> DomainResult<String> {
        Err(DomainError::internal("unused"))
    }
}

#[derive(Default)]
struct NoopAudit;
#[async_trait]
impl AuditRepository for NoopAudit {
    async fn record(&self, _: NewAuditEntry) -> DomainResult<()> {
        Ok(())
    }
    async fn list(&self, _: Pagination) -> DomainResult<Page<AuditRecord>> {
        Err(DomainError::internal("unused"))
    }
}

// An OutboundRepository that reads as empty (valid default snapshot) and whose
// mutators are never reached by a publish.
#[derive(Default)]
struct EmptyOutbound;
fn unused<T>() -> DomainResult<T> {
    Err(DomainError::internal("unused in publish"))
}
#[async_trait]
impl OutboundRepository for EmptyOutbound {
    async fn list_listeners(&self) -> DomainResult<Vec<Listener>> {
        Ok(vec![])
    }
    async fn create_listener(&self, _: NewListener) -> DomainResult<Listener> {
        unused()
    }
    async fn update_listener(&self, _: Uuid, _: NewListener) -> DomainResult<Listener> {
        unused()
    }
    async fn list_vmtas(&self) -> DomainResult<Vec<Vmta>> {
        Ok(vec![])
    }
    async fn create_vmta(&self, _: NewVmta) -> DomainResult<Vmta> {
        unused()
    }
    async fn update_vmta(&self, _: Uuid, _: NewVmta) -> DomainResult<Vmta> {
        unused()
    }
    async fn list_vmta_groups(&self) -> DomainResult<Vec<VmtaGroup>> {
        Ok(vec![])
    }
    async fn create_vmta_group(&self, _: NewVmtaGroup) -> DomainResult<VmtaGroup> {
        unused()
    }
    async fn update_vmta_group(&self, _: Uuid, _: NewVmtaGroup) -> DomainResult<VmtaGroup> {
        unused()
    }
    async fn list_routing_rules(&self) -> DomainResult<Vec<RoutingRule>> {
        Ok(vec![])
    }
    async fn create_routing_rule(&self, _: NewRoutingRule) -> DomainResult<RoutingRule> {
        unused()
    }
    async fn update_routing_rule(&self, _: Uuid, _: NewRoutingRule) -> DomainResult<RoutingRule> {
        unused()
    }
    async fn list_warmup(&self) -> DomainResult<Vec<WarmupSchedule>> {
        Ok(vec![])
    }
    async fn create_warmup(&self, _: NewWarmupSchedule) -> DomainResult<WarmupSchedule> {
        unused()
    }
    async fn update_warmup(&self, _: Uuid, _: NewWarmupSchedule) -> DomainResult<WarmupSchedule> {
        unused()
    }
    async fn set_warmup_status(&self, _: Uuid, _: &str) -> DomainResult<WarmupSchedule> {
        unused()
    }
    async fn list_blueprints(&self) -> DomainResult<Vec<DeliveryBlueprint>> {
        Ok(vec![])
    }
    async fn create_blueprint(&self, _: NewBlueprint) -> DomainResult<DeliveryBlueprint> {
        unused()
    }
    async fn update_blueprint(&self, _: Uuid, _: NewBlueprint) -> DomainResult<DeliveryBlueprint> {
        unused()
    }
    async fn list_automation(&self) -> DomainResult<Vec<AutomationRule>> {
        Ok(vec![])
    }
    async fn create_automation(&self, _: NewAutomationRule) -> DomainResult<AutomationRule> {
        unused()
    }
    async fn update_automation(
        &self,
        _: Uuid,
        _: NewAutomationRule,
    ) -> DomainResult<AutomationRule> {
        unused()
    }
}

#[tokio::test]
async fn publish_refused_when_postgres_is_down_and_kumod_untouched() {
    let mta = Arc::new(RecordingMta::default());
    let svc = PolicyService::new(
        Arc::new(EmptyOutbound),
        Arc::new(PgDownConfigState),
        Arc::new(NoopAudit),
        mta.clone(),
    );

    let err = svc.publish("op@example.com", 1).await.unwrap_err();
    // Dependency error ⇒ the API maps it to 503 Service Unavailable.
    assert!(
        format!("{err}").contains("database"),
        "PG-down must surface as a dependency error, got: {err}"
    );
    assert_eq!(
        *mta.installs.lock().unwrap(),
        0,
        "publish must NOT touch kumod when the config_state write fails"
    );
}
