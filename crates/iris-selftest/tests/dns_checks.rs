//! DNS / DKIM / SPF check logic over a fake resolver (T011, T012, T013).

mod common;
use common::FakeDns;
use iris_selftest::dns::{check_bounce_domain, check_dkim, check_dmarc, check_spf, check_vmta};
use iris_selftest::report::CheckStatus;
use iris_selftest::spf::{Evaluator, SpfVerdict};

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
    let dns = FakeDns::default()
        .txt("example.com", &["v=spf1 include:_spf.provider.net -all"])
        .txt("_spf.provider.net", &["v=spf1 ip4:198.51.100.0/24 -all"]);
    let out = check_spf(&dns, "example.com", &["203.0.113.11".into()]).await;
    assert_eq!(status(&out, "spf_authorizes_ip"), CheckStatus::Warn);
}

/// Spec 018: evaluated as receivers do, not searched for the address as text.
#[tokio::test]
async fn spf_is_evaluated() {
    use SpfVerdict::{Authorized, NotAuthorized};
    let dns = FakeDns::default()
        .txt("inc.test", &["other", "v=spf1 include:a.test ~all"])
        .txt(
            "a.test",
            &["v=spf1 -ip4:203.0.113.99 ip4:203.0.113.0/24 ip6:2001:db8::/32 -all"],
        )
        .txt("redirect.test", &["v=spf1 exp=x.test redirect=a.test"])
        .txt("hosts.test", &["V=SPF1 a:www.test/30 mx//64 -all"])
        .txt("neutral.test", &["v=spf1 ?ip4:203.0.113.5"])
        .txt("prefix.test", &["v=spf1 ip4:203.0.113.55 -all"])
        .a("www.test", &["198.51.100.4"])
        .mx("hosts.test", &["m.test."])
        .a("m.test", &["192.0.2.1", "2001:db8:1::1"]);
    for (domain, ip, wanted) in [
        ("inc.test", "203.0.113.7", Authorized),
        ("inc.test", "203.0.113.99", NotAuthorized),
        ("inc.test", "198.51.100.1", NotAuthorized),
        ("redirect.test", "2001:db8:5::1", Authorized),
        ("hosts.test", "198.51.100.7", Authorized),
        ("hosts.test", "198.51.100.8", NotAuthorized),
        ("hosts.test", "192.0.2.1", Authorized),
        ("hosts.test", "192.0.2.2", NotAuthorized),
        ("hosts.test", "2001:db8:1::ffff", Authorized),
        ("neutral.test", "203.0.113.5", NotAuthorized),
        // The old text search took 203.0.113.5 for a part of 203.0.113.55.
        ("prefix.test", "203.0.113.5", NotAuthorized),
    ] {
        let verdict = Evaluator::new(&dns)
            .verdict(domain, ip.parse().unwrap())
            .await;
        assert_eq!(verdict, wanted, "{domain} {ip}");
    }
}

#[tokio::test]
async fn spf_records_that_receivers_refuse_are_invalid() {
    let mut dns = FakeDns::default()
        .txt("loop.test", &["v=spf1 include:loop.test -all"])
        .txt("typo.test", &["v=spf1 ipv4:192.0.2.1 -all"])
        .txt("bits.test", &["v=spf1 ip4:192.0.2.1/33 -all"])
        .txt("none.test", &["v=spf1 include:missing.test -all"])
        .txt(
            "empty.test",
            &["v=spf1 a:x1.test a:x2.test a:x3.test ip4:192.0.2.1 -all"],
        )
        .txt("macro.test", &["v=spf1 exists:%{i}.x.test -all"])
        .txt("down.test", &["v=spf1 include:error.test -all"]);
    dns.errors.push("error.test".into());
    let ip = "192.0.2.1".parse().unwrap();
    for domain in [
        "loop.test",
        "typo.test",
        "bits.test",
        "none.test",
        "empty.test",
    ] {
        let verdict = Evaluator::new(&dns).verdict(domain, ip).await;
        assert!(
            matches!(verdict, SpfVerdict::Invalid(_)),
            "{domain}: {verdict:?}"
        );
        let out = check_spf(&dns, domain, &["192.0.2.1".into()]).await;
        assert_eq!(status(&out, "spf_authorizes_ip"), CheckStatus::Fail);
    }
    for domain in ["macro.test", "down.test"] {
        let verdict = Evaluator::new(&dns).verdict(domain, ip).await;
        assert!(
            matches!(verdict, SpfVerdict::Unsure(_)),
            "{domain}: {verdict:?}"
        );
    }
    // Behind NAT, receivers see another address.
    let out = check_spf(&dns, "typo.test", &["10.0.0.1".into(), "fd00::1".into()]).await;
    assert_eq!(out.len(), 1);
}

#[tokio::test]
async fn dmarc_is_found_and_its_policy_checked() {
    let mut dns = FakeDns::default()
        .txt("_dmarc.good.test", &["v=DMARC1; p=reject; sp=wrong"])
        .txt(
            "_dmarc.two.test",
            &["v=DMARC1; p=none", "v=DMARC1; p=reject"],
        )
        .txt("_dmarc.empty.test", &["v=DMARC1; rua=mailto:a@b.test"])
        .txt("_dmarc.mid.org.test", &["v=DMARC1; p=none"])
        .txt("_dmarc.co.uk", &["v=DMARC1; p=none"])
        .txt("_dmarc.other.test", &["v=spf1 -all"]);
    dns.errors.push("_dmarc.down.test".into());
    for (domain, wanted) in [
        ("good.test", CheckStatus::Pass),
        ("www.news.good.test", CheckStatus::Fail), // sp= counts for subdomains
        ("a.empty.test", CheckStatus::Fail),
        // Receivers ask for the domain and its organisation, not for what is between.
        ("a.mid.org.test", CheckStatus::Warn),
        ("shop.co.uk", CheckStatus::Warn),
        ("two.test", CheckStatus::Fail),
        ("other.test", CheckStatus::Warn),
        ("nothing.test", CheckStatus::Warn),
        ("down.test", CheckStatus::Unknown),
    ] {
        let out = check_dmarc(&dns, domain).await;
        assert_eq!(status(&out, "dmarc_present"), wanted, "{domain}: {out:?}");
    }
}

/// Spec 026.
#[tokio::test]
async fn bounces_must_find_their_way_back() {
    let dns = FakeDns::default()
        .mx("b.ok.test", &["mx1.test."])
        .a("mx1.test", &["203.0.113.11"])
        .txt("b.ok.test", &["v=spf1 ip4:203.0.113.11 -all"])
        .mx("b.old.test", &["mx1.test.", "old.test."])
        .a("old.test", &["198.51.100.9"])
        .mx("b.dead.test", &["gone.test."]);
    let ips = ["203.0.113.11".to_string()];
    for (domain, want, detail) in [
        ("b.ok.test", CheckStatus::Pass, "mx1.test."),
        ("b.none.test", CheckStatus::Fail, "no MX record"),
        (
            "b.old.test",
            CheckStatus::Warn,
            "leads to old.test. (198.51.100.9)",
        ),
        (
            "b.dead.test",
            CheckStatus::Warn,
            "without an address: gone.test.",
        ),
    ] {
        let out = check_bounce_domain(&dns, domain, &ips).await;
        let mx = out.iter().find(|r| r.check_name == "bounce_mx").unwrap();
        assert_eq!(mx.status, want, "{domain}");
        assert_eq!(mx.observed.as_deref(), Some(detail));
    }
    let out = check_bounce_domain(&dns, "b.ok.test", &ips).await;
    assert_eq!(status(&out, "spf_present"), CheckStatus::Pass);
    let mut dns = FakeDns::default();
    dns.errors.push("b.ok.test".into());
    let out = check_bounce_domain(&dns, "b.ok.test", &ips).await;
    assert_eq!(status(&out, "bounce_mx"), CheckStatus::Unknown);
}
