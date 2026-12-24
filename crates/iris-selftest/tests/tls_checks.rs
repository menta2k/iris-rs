//! TLS check logic over fixed inspections (T014).

use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use iris_selftest::probe::TlsInspection;
use iris_selftest::report::CheckStatus;
use iris_selftest::tls::results_from;

const NEAR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

fn status(results: &[iris_selftest::report::CheckResult], name: &str) -> Option<CheckStatus> {
    results
        .iter()
        .find(|r| r.check_name == name)
        .map(|r| r.status)
}

fn insp(trusted: bool, days: i64, hostname_ok: Option<bool>) -> TlsInspection {
    TlsInspection {
        chain_trusted: trusted,
        not_after: Some(Utc::now() + ChronoDuration::days(days)),
        hostname_matches: hostname_ok,
        issuer: Some("CN=Test CA".into()),
        error: None,
    }
}

#[test]
fn trusted_valid_is_all_pass() {
    let out = results_from("smtp.example.com", &insp(true, 90, Some(true)), NEAR);
    assert_eq!(status(&out, "tls_chain"), Some(CheckStatus::Pass));
    assert_eq!(status(&out, "tls_expiry"), Some(CheckStatus::Pass));
    assert_eq!(status(&out, "tls_hostname"), Some(CheckStatus::Pass));
}

#[test]
fn expired_is_fail() {
    let out = results_from("smtp.example.com", &insp(true, -1, Some(true)), NEAR);
    assert_eq!(status(&out, "tls_expiry"), Some(CheckStatus::Fail));
}

#[test]
fn near_expiry_is_warn() {
    let out = results_from("smtp.example.com", &insp(true, 10, Some(true)), NEAR);
    assert_eq!(status(&out, "tls_expiry"), Some(CheckStatus::Warn));
}

#[test]
fn hostname_mismatch_is_fail() {
    let out = results_from("smtp.example.com", &insp(true, 90, Some(false)), NEAR);
    assert_eq!(status(&out, "tls_hostname"), Some(CheckStatus::Fail));
}

#[test]
fn untrusted_chain_is_fail_with_issuer() {
    let out = results_from("smtp.example.com", &insp(false, 90, Some(true)), NEAR);
    assert_eq!(status(&out, "tls_chain"), Some(CheckStatus::Fail));
    let chain = out.iter().find(|r| r.check_name == "tls_chain").unwrap();
    assert!(chain.observed.as_ref().unwrap().contains("Test CA"));
}

#[test]
fn transport_error_is_single_unknown() {
    let insp = TlsInspection {
        chain_trusted: false,
        not_after: None,
        hostname_matches: None,
        issuer: None,
        error: Some("connect refused".into()),
    };
    let out = results_from("smtp.example.com", &insp, NEAR);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].status, CheckStatus::Unknown);
}
