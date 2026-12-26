//! T034 [US4] — a config publish whose Postgres write fails (PG offline) is
//! refused with a dependency error (→ 503) and NEVER touches kumod: the
//! config_state write is a hard precondition (FR-006/007). The publish path has
//! no MTA reference at all, so this also proves the mail plane is untouched.

mod support;

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::repo::*;
use iris_core::{AppliedConfig, DomainError, DomainResult, PublishedConfig};
use iris_policy::PolicyService;
use support::{EmptyOutbound, NoopAudit, RecordingMta};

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
