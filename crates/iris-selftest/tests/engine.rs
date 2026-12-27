//! Engine orchestration: full report, isolation/timeout, empty categories (T020a, T027, T028).

mod common;
use std::sync::Arc;
use std::time::Duration;

use common::{FakeDns, FakeTls};
use iris_selftest::probe::TlsInspection;
use iris_selftest::report::{AggregateVerdict, CheckCategory, CheckStatus};
use iris_selftest::target::{CheckTarget, SelfTestOptions, TlsEndpointKind};
use iris_selftest::{engine, SelfTestOptions as Opts};

fn good_tls() -> FakeTls {
    FakeTls(TlsInspection {
        chain_trusted: true,
        not_after: Some(chrono::Utc::now() + chrono::Duration::days(90)),
        hostname_matches: Some(true),
        issuer: Some("CN=CA".into()),
        error: None,
    })
}

fn targets() -> Vec<CheckTarget> {
    vec![
        CheckTarget::Vmta {
            ehlo_hostname: "mta1.example.com".into(),
            egress_ip: "203.0.113.11".into(),
        },
        CheckTarget::DkimDomain {
            domain: "example.com".into(),
            selector: "default".into(),
            configured_public_key: "ABCDEF".into(),
        },
        CheckTarget::SendingDomain {
            domain: "example.com".into(),
            egress_ips: vec!["203.0.113.11".into()],
        },
        CheckTarget::Dmarc {
            domain: "example.com".into(),
        },
        CheckTarget::TlsEndpoint {
            kind: TlsEndpointKind::ListenerCert,
            hostname: "smtp.example.com".into(),
            cert_path: Some("/tmp/x.pem".into()),
            target_domain: None,
        },
    ]
}

fn healthy_dns() -> FakeDns {
    FakeDns::default()
        .a("mta1.example.com", &["203.0.113.11"])
        .ptr("203.0.113.11", &["mta1.example.com."])
        .a("mta1.example.com.", &["203.0.113.11"])
        .mx("mta1.example.com", &["mx.example.com."])
        .txt("default._domainkey.example.com", &["v=DKIM1; p=ABCDEF"])
        .txt("example.com", &["v=spf1 ip4:203.0.113.11 -all"])
        .txt("_dmarc.example.com", &["v=DMARC1; p=reject"])
}

#[tokio::test]
async fn full_report_is_healthy_and_has_all_categories() {
    let report = engine::run(
        targets(),
        Opts::default(),
        Arc::new(healthy_dns()),
        Arc::new(good_tls()),
    )
    .await;
    assert_eq!(report.verdict, AggregateVerdict::Healthy);
    for cat in [
        CheckCategory::Dns,
        CheckCategory::Dkim,
        CheckCategory::Spf,
        CheckCategory::Dmarc,
        CheckCategory::Tls,
    ] {
        let g = report.groups.iter().find(|g| g.category == cat).unwrap();
        assert!(!g.results.is_empty(), "{cat:?} should have results");
        assert!(g.empty_reason.is_none());
    }
    assert!(report.counts.pass > 0);
}

#[tokio::test]
async fn one_timing_out_target_does_not_abort_the_rest() {
    // DNS probe sleeps longer than the per-check timeout → the VMTA + DKIM + SPF checks (which use
    // DNS) time out to `unknown`, but the TLS target (fast) still produces real results.
    let slow = healthy_dns().with_delay(Duration::from_millis(400));
    let opts = SelfTestOptions {
        per_check_timeout: Duration::from_millis(100),
        ..Opts::default()
    };
    let report = engine::run(targets(), opts, Arc::new(slow), Arc::new(good_tls())).await;

    let tls = report
        .groups
        .iter()
        .find(|g| g.category == CheckCategory::Tls)
        .unwrap();
    assert!(
        tls.results.iter().any(|r| r.status == CheckStatus::Pass),
        "TLS results must still be produced while DNS checks time out"
    );
    let dns = report
        .groups
        .iter()
        .find(|g| g.category == CheckCategory::Dns)
        .unwrap();
    assert!(
        dns.results.iter().all(|r| r.status == CheckStatus::Unknown),
        "timed-out DNS target maps to unknown"
    );
    // Report still completes with a verdict (not healthy — it has unknowns).
    assert_eq!(report.verdict, AggregateVerdict::Warnings);
}

#[tokio::test]
async fn empty_category_reports_nothing_to_check() {
    // Only a VMTA (DNS) target → DKIM/SPF/TLS are empty categories.
    let only_vmta = vec![CheckTarget::Vmta {
        ehlo_hostname: "mta1.example.com".into(),
        egress_ip: "203.0.113.11".into(),
    }];
    let report = engine::run(
        only_vmta,
        Opts::default(),
        Arc::new(healthy_dns()),
        Arc::new(good_tls()),
    )
    .await;
    for cat in [CheckCategory::Dkim, CheckCategory::Spf, CheckCategory::Tls] {
        let g = report.groups.iter().find(|g| g.category == cat).unwrap();
        assert_eq!(g.empty_reason.as_deref(), Some("nothing to check"));
        assert!(g.results.is_empty());
    }
    // Empty categories don't drag the verdict down.
    assert_eq!(report.verdict, AggregateVerdict::Healthy);
}

#[tokio::test]
async fn empty_target_set_is_healthy() {
    let report = engine::run(
        vec![],
        Opts::default(),
        Arc::new(FakeDns::default()),
        Arc::new(good_tls()),
    )
    .await;
    assert_eq!(report.verdict, AggregateVerdict::Healthy);
    assert!(report.groups.iter().all(|g| g.empty_reason.is_some()));
}
