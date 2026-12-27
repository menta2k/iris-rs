//! T034 [US4] — a config publish whose Postgres write fails (PG offline) is
//! refused with a dependency error (→ 503) and NEVER touches kumod: the
//! config_state write is a hard precondition (FR-006/007).

mod support;

use std::sync::Arc;

use iris_core::{ConfigCatalog, ErrorKind};
use iris_policy::{ApplyRequest, PolicyService};
use support::{FakeAudit, FakeCatalog, FakeState, RecordingMta};

fn service(mta: &Arc<RecordingMta>, audit: &Arc<FakeAudit>) -> PolicyService {
    let down = FakeState {
        down: true,
        ..Default::default()
    };
    PolicyService::new(
        Arc::new(FakeCatalog::with(ConfigCatalog::default())),
        Arc::new(down),
        audit.clone(),
        mta.clone(),
    )
}

#[tokio::test]
async fn publish_refused_when_postgres_is_down_and_kumod_untouched() {
    let (mta, audit) = Default::default();
    let err = service(&mta, &audit)
        .publish(&ApplyRequest::by("op@example.com"), 1)
        .await
        .unwrap_err();
    // Dependency error ⇒ the API maps it to 503 Service Unavailable.
    assert_eq!(err.kind(), ErrorKind::Dependency, "{err}");
    let installs = *mta.installs.lock().unwrap();
    assert_eq!(installs, 0, "publish must NOT touch kumod");
}

/// Without a cluster the policy is installed first, so say that it is in use.
#[tokio::test]
async fn an_installed_policy_that_is_not_recorded_is_reported() {
    let (mta, audit) = Default::default();
    let err = service(&mta, &audit)
        .apply(&ApplyRequest::by("op@example.com"))
        .await
        .unwrap_err();
    assert_eq!(*mta.installs.lock().unwrap(), 1);
    assert!(err.message.contains("uses the new configuration"), "{err}");
    let audited = audit.0.lock().unwrap();
    assert!(
        !audited[0].success
            && audited[0].detail["message"]
                .as_str()
                .unwrap()
                .contains("could not be recorded")
    );
}
