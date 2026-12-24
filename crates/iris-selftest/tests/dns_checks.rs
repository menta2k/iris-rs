//! DNS / DKIM / SPF check logic over a fake resolver (T011, T012, T013).

mod common;
use common::FakeDns;
use iris_selftest::dns::{check_dkim, check_spf, check_vmta};
use iris_selftest::report::CheckStatus;

fn status(results: &[iris_selftest::report::CheckResult], name: &str) -> CheckStatus {
    results
        .iter()
        .find(|r| r.check_name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .status
}

#[tokio::test]
async fn vmta_all_green_with_fcrdns() {
    let dns = FakeDns::default()
        .a("mta1.example.com", &["203.0.113.11"])
        .ptr("203.0.113.11", &["mta1.example.com."])
        .a("mta1.example.com.", &["203.0.113.11"])
        .mx("mta1.example.com", &["mx.example.com."]);
    let out = check_vmta(&dns, "mta1.example.com", "203.0.113.11").await;
    assert_eq!(status(&out, "ehlo_a"), CheckStatus::Pass);
    assert_eq!(status(&out, "egress_ptr"), CheckStatus::Pass);
    assert_eq!(status(&out, "ptr_fcrdns"), CheckStatus::Pass);
    assert_eq!(status(&out, "mx"), CheckStatus::Pass);
}

#[tokio::test]
async fn vmta_no_a_no_ptr() {
    let dns = FakeDns::default();
    let out = check_vmta(&dns, "mta1.example.com", "203.0.113.11").await;
    assert_eq!(status(&out, "ehlo_a"), CheckStatus::Fail);
    assert_eq!(status(&out, "egress_ptr"), CheckStatus::Fail);
    assert_eq!(status(&out, "mx"), CheckStatus::Warn); // EHLO host with no MX is a warn, not fail
}

#[tokio::test]
async fn vmta_ptr_without_fcrdns_is_warn() {
    let dns = FakeDns::default()
        .a("mta1.example.com", &["203.0.113.11"])
        .ptr("203.0.113.11", &["other.example.net."])
        .a("other.example.net.", &["198.51.100.9"]); // does not resolve back to .11
    let out = check_vmta(&dns, "mta1.example.com", "203.0.113.11").await;
    assert_eq!(status(&out, "egress_ptr"), CheckStatus::Pass);
    assert_eq!(status(&out, "ptr_fcrdns"), CheckStatus::Warn);
}

#[tokio::test]
async fn vmta_unparseable_ip_is_unknown() {
    let dns = FakeDns::default().a("h", &["203.0.113.11"]);
    let out = check_vmta(&dns, "h", "not-an-ip").await;
    assert_eq!(status(&out, "egress_ptr"), CheckStatus::Unknown);
}

#[tokio::test]
async fn vmta_resolver_error_is_unknown() {
    let mut dns = FakeDns::default();
    dns.errors.push("mta1.example.com".into());
    let out = check_vmta(&dns, "mta1.example.com", "203.0.113.11").await;
    assert_eq!(status(&out, "ehlo_a"), CheckStatus::Unknown);
}

#[tokio::test]
async fn dkim_match_mismatch_absent() {
    let name = "default._domainkey.example.com";
    // match
    let dns = FakeDns::default().txt(name, &["v=DKIM1; k=rsa; p=ABCDEF"]);
    let out = check_dkim(&dns, "example.com", "default", "ABCDEF").await;
    assert_eq!(status(&out, "dkim_txt"), CheckStatus::Pass);
    assert_eq!(status(&out, "dkim_key_match"), CheckStatus::Pass);
    // mismatch
    let out = check_dkim(&dns, "example.com", "default", "ZZZZ").await;
    assert_eq!(status(&out, "dkim_key_match"), CheckStatus::Fail);
    // absent
    let dns = FakeDns::default();
    let out = check_dkim(&dns, "example.com", "default", "ABCDEF").await;
    assert_eq!(status(&out, "dkim_txt"), CheckStatus::Fail);
}

#[tokio::test]
async fn spf_present_absent_multi() {
    // absent
    let out = check_spf(&FakeDns::default(), "example.com", &[]).await;
    assert_eq!(status(&out, "spf_present"), CheckStatus::Fail);
    // present single
    let dns = FakeDns::default().txt("example.com", &["v=spf1 ip4:203.0.113.11 -all"]);
    let out = check_spf(&dns, "example.com", &["203.0.113.11".into()]).await;
    assert_eq!(status(&out, "spf_present"), CheckStatus::Pass);
    assert_eq!(status(&out, "spf_authorizes_ip"), CheckStatus::Pass);
    // multiple spf records
    let dns = FakeDns::default().txt("example.com", &["v=spf1 -all", "v=spf1 include:x -all"]);
    let out = check_spf(&dns, "example.com", &[]).await;
    assert_eq!(status(&out, "spf_multi"), CheckStatus::Fail);
}

#[tokio::test]
async fn spf_present_but_ip_not_listed_is_warn() {
    let dns = FakeDns::default().txt("example.com", &["v=spf1 include:_spf.provider.net -all"]);
    let out = check_spf(&dns, "example.com", &["203.0.113.11".into()]).await;
    assert_eq!(status(&out, "spf_authorizes_ip"), CheckStatus::Warn);
}
