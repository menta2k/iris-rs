//! Spec 009 FR-011/FR-017 — a saved bounce domain is used in the policy when
//! signed return addresses (VERP) are on, and changes nothing otherwise.

mod support;

use std::sync::Arc;

use iris_core::snapshot::VerpSettings;
use iris_core::ConfigCatalog;
use iris_policy::PolicyService;
use support::{FakeAudit, FakeCatalog, FakeState, RecordingMta};

fn service(verp_enabled: bool, saved: &str) -> PolicyService {
    let catalog = ConfigCatalog {
        bounce_domain: saved.into(),
        ..Default::default()
    };
    with_catalog(verp_enabled, FakeCatalog::with(catalog))
}

fn with_catalog(verp_enabled: bool, catalog: FakeCatalog) -> PolicyService {
    PolicyService::new(
        Arc::new(catalog),
        Arc::new(FakeState::default()),
        Arc::new(FakeAudit::default()),
        Arc::new(RecordingMta::default()),
    )
    .with_suppression_redis("redis://127.0.0.1/0", false)
    .with_verp(VerpSettings {
        enabled: verp_enabled,
        default_bounce_domain: "yaml.example.com".into(),
        ..Default::default()
    })
}

async fn render(svc: PolicyService) -> String {
    let policy = svc.pending().await.unwrap().policy;
    assert!(policy.is_valid(), "{:?}", policy.lint_issues);
    policy.content
}

#[tokio::test]
async fn the_saved_domain_replaces_the_configured_one() {
    let policy = render(service(true, "Saved.example.com")).await;
    assert!(policy.contains("IRIS_BOUNCE_DEFAULT = 'saved.example.com'"));
    // Mail sent before the change still bounces to the configured domain.
    assert!(policy.contains("IRIS_BOUNCE_DOMAINS['yaml.example.com'] = true"));
}

#[tokio::test]
async fn an_empty_domain_or_no_verp_changes_nothing() {
    for (verp, saved) in [
        (true, ""),
        (true, "yaml.example.com"),
        (true, "bounces@example.com"), // stored by an earlier version, unchecked
        (true, "x'] = 1 --"),
        (false, ""),
        (false, "saved.example.com"),
    ] {
        let before = render(service(verp, "")).await;
        let with = render(service(verp, saved)).await;
        assert_eq!(with, before, "verp {verp}, saved {saved:?}");
    }
}

/// Falling back to another domain would silently change where bounces go.
#[tokio::test]
async fn unreadable_settings_stop_the_render() {
    let svc = with_catalog(true, FakeCatalog::default());
    assert!(svc.pending().await.is_err());
}
