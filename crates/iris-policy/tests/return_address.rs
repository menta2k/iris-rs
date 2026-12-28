//! Spec 026: signed return addresses as a setting of the whole cluster.

mod support;

use std::sync::Arc;

use iris_core::config_history::{CatalogDkim, CatalogInbound};
use iris_core::entity::GlobalSettings;
use iris_core::snapshot::{BounceDomainMapping, InboundRouteEntry, VerpSettings};
use iris_core::ConfigCatalog;
use iris_policy::PolicyService;
use support::{FakeAudit, FakeCatalog, FakeState, RecordingMta};

const KEY: &str = "/opt/kumomta/etc/dkim/iris-return-address.key";

fn dkim(domain: &str, enabled: bool) -> CatalogDkim {
    CatalogDkim {
        domain: domain.into(),
        selector: "s1".into(),
        enabled,
    }
}

fn catalog(on: bool, bounce_domain: &str) -> ConfigCatalog {
    ConfigCatalog {
        bounce_domain: bounce_domain.into(),
        signed_return_addresses: on,
        dkim: vec![
            dkim("jobs.test", true),
            dkim("Cars.test", true),
            dkim("off.test", false),
        ],
        ..Default::default()
    }
}

fn service(configured: VerpSettings, catalog: ConfigCatalog) -> PolicyService {
    PolicyService::new(
        Arc::new(FakeCatalog::with(catalog)),
        Arc::new(FakeState::default()),
        Arc::new(FakeAudit::default()),
        Arc::new(RecordingMta::default()),
    )
    .with_suppression_redis("redis://127.0.0.1/0", false)
    .with_verp(configured)
}

async fn render(configured: VerpSettings, catalog: ConfigCatalog) -> String {
    let policy = service(configured, catalog).pending().await.unwrap().policy;
    assert!(policy.is_valid(), "{:?}", policy.lint_issues);
    policy.content
}

fn from_file() -> VerpSettings {
    VerpSettings {
        enabled: true,
        default_bounce_domain: "yaml.test".into(),
        domain_map: vec![BounceDomainMapping {
            from_domain: "cars.test".into(),
            bounce_domain: "b.cars.test".into(),
        }],
        hmac_len: 20,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_pattern_gives_every_sending_domain_its_own_bounce_domain() {
    let policy = render(VerpSettings::default(), catalog(true, "bounce.{domain}")).await;
    for expected in [
        "IRIS_BOUNCE_BY_FROM['cars.test'] = 'bounce.cars.test'",
        "IRIS_BOUNCE_BY_FROM['jobs.test'] = 'bounce.jobs.test'",
        "IRIS_BOUNCE_DOMAINS['bounce.jobs.test'] = true",
        "IRIS_BOUNCE_DEFAULT = ''",
        &format!("IRIS_VERP_KEY = '{KEY}'"),
        "IRIS_VERP_HMAC_LEN = 16",
    ] {
        assert!(policy.contains(expected), "{expected}\n{policy}");
    }
    assert!(!policy.contains("off.test"));
    assert!(!policy.contains("IRIS_VERP_SECRET"), "not the environment");
}

#[tokio::test]
async fn a_fixed_domain_is_used_by_all() {
    let policy = render(VerpSettings::default(), catalog(true, "bounce.test")).await;
    assert!(policy.contains("IRIS_BOUNCE_DEFAULT = 'bounce.test'"));
    assert!(!policy.contains("IRIS_BOUNCE_BY_FROM['"));
}

#[tokio::test]
async fn nothing_changes_until_it_is_turned_on() {
    for configured in [VerpSettings::default(), from_file()] {
        let before = render(configured.clone(), catalog(false, "")).await;
        let saved = render(configured, catalog(false, "bounce.{domain}")).await;
        assert_eq!(saved, before);
        assert!(!saved.contains("iris-return-address"));
    }
}

/// Mail that was signed before is still on its way.
#[tokio::test]
async fn it_replaces_the_configuration_file_but_takes_its_bounces() {
    let policy = render(from_file(), catalog(true, "bounce.{domain}")).await;
    assert!(policy.contains("IRIS_BOUNCE_BY_FROM['cars.test'] = 'bounce.cars.test'"));
    assert!(policy.contains("IRIS_BOUNCE_DEFAULT = ''"));
    for accepted in ["yaml.test", "b.cars.test"] {
        assert!(policy.contains(&format!("IRIS_BOUNCE_DOMAINS['{accepted}'] = true")));
    }
}

/// Nodes with an earlier version would sign with an empty secret.
#[tokio::test]
async fn only_the_new_form_needs_a_newer_iris() {
    for (configured, on, format) in [
        (VerpSettings::default(), false, 1),
        (from_file(), false, 1),
        (VerpSettings::default(), true, 2),
    ] {
        let service = service(configured, catalog(on, "bounce.{domain}"));
        let request = iris_policy::ApplyRequest::default();
        let published = service.publish(&request, 3).await.unwrap();
        assert_eq!(published.policy_format, format);
    }
}

#[tokio::test]
async fn a_bounce_domain_must_be_used_for_nothing_else() {
    let mut catalog = catalog(true, "");
    catalog.dkim.push(dkim("news.jobs.test", false));
    catalog.inbound_routes.push(CatalogInbound {
        route: InboundRouteEntry {
            domain: "help@in.cars.test".into(),
            match_kind: "address".into(),
            ..Default::default()
        },
        enabled: true,
        has_secret: false,
    });
    for (wanted, refused) in [
        ("bounce.{domain}", None),
        ("bounce.test", None),
        ("", None),
        ("cars.test", Some("cars.test is a sending domain")),
        ("news.{domain}", Some("news.jobs.test is a sending domain")),
        (
            "in.{domain}",
            Some("in.cars.test is the domain of an inbound route"),
        ),
    ] {
        let settings = GlobalSettings {
            bounce_domain: wanted.into(),
            signed_return_addresses: true,
            ..Default::default()
        };
        let service = service(VerpSettings::default(), catalog.clone());
        match (service.check_bounce_domains(&settings).await, refused) {
            (Ok(()), None) => {}
            (Err(e), Some(text)) => assert!(e.to_string().contains(text), "{e}"),
            (got, _) => panic!("{wanted}: {got:?}"),
        }
        // Also if it became one later.
        if refused.is_some() {
            catalog.bounce_domain = wanted.into();
            let policy = render(VerpSettings::default(), catalog.clone()).await;
            let taken = refused.unwrap().split(' ').next().unwrap();
            assert!(!policy.contains(&format!("'{taken}'] = true")), "{policy}");
            assert!(!policy.contains(&format!("DEFAULT = '{taken}'")));
        }
    }
}
