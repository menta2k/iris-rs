//! Spec 009 FR-011/FR-017 — a saved bounce domain is used in the policy when
//! signed return addresses (VERP) are on, and changes nothing otherwise.

mod support;

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::entity::GlobalSettings;
use iris_core::repo::*;
use iris_core::snapshot::VerpSettings;
use iris_core::{AppliedConfig, DomainError, DomainResult, PublishedConfig};
use iris_policy::PolicyService;
use support::{EmptyOutbound, NoopAudit, RecordingMta};

struct NoState;
#[async_trait]
impl ConfigStateRepository for NoState {
    async fn get(&self) -> DomainResult<AppliedConfig> {
        Ok(AppliedConfig::default())
    }
    async fn set(&self, _: &str, _: &str, _: &str, _: &str) -> DomainResult<()> {
        Ok(())
    }
    async fn publish(&self, _: &PublishedConfig<'_>) -> DomainResult<()> {
        Ok(())
    }
}

/// `None` cannot be read.
struct Saved(Option<&'static str>);
#[async_trait]
impl GlobalSettingsRepository for Saved {
    async fn get(&self) -> DomainResult<GlobalSettings> {
        let domain = self.0.ok_or_else(|| DomainError::dependency("down"))?;
        Ok(GlobalSettings {
            bounce_domain: domain.into(),
            ..Default::default()
        })
    }
    async fn update(&self, s: GlobalSettings) -> DomainResult<GlobalSettings> {
        Ok(s)
    }
}

fn service(verp_enabled: bool) -> PolicyService {
    PolicyService::new(
        Arc::new(EmptyOutbound),
        Arc::new(NoState),
        Arc::new(NoopAudit),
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
    let policy = svc.preview().await.unwrap();
    assert!(policy.is_valid(), "{:?}", policy.lint_issues);
    policy.content
}

#[tokio::test]
async fn the_saved_domain_replaces_the_configured_one() {
    let saved = Arc::new(Saved(Some("Saved.example.com")));
    let policy = render(service(true).with_global_settings(saved)).await;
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
        let before = render(service(verp)).await;
        let with = service(verp).with_global_settings(Arc::new(Saved(Some(saved))));
        assert_eq!(render(with).await, before, "verp {verp}, saved {saved:?}");
    }
}

/// Falling back to another domain would silently change where bounces go.
#[tokio::test]
async fn unreadable_settings_stop_the_render() {
    let svc = service(true).with_global_settings(Arc::new(Saved(None)));
    assert!(svc.preview().await.is_err());
}
