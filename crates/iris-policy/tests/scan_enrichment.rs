//! Spec 004 US5 (T035): a scanning-on route with enrichment configured emits the
//! `X-Spam-Score`/`X-Rspamd-Action`/`X-Spam*` header logic per verdict and streams
//! a result row; the scan path is fail-open; scanning off or enrichment off adds
//! nothing, and the default render stays byte-identical (golden covers that).

use iris_core::snapshot::{InboundRouteEntry, ResolvedGlobalSettings, ScanEnrichment};
use iris_core::ConfigSnapshot;
use iris_policy::render;

fn scanning_route() -> InboundRouteEntry {
    InboundRouteEntry {
        domain: "mail.example.com".into(),
        kind: "maildir".into(),
        destination: "/var/mail/domain_part".into(),
        spam_scan: "tag".into(),
        webhook_sign: false,
        match_kind: "domain".into(),
    }
}

fn snap(enrichment: ScanEnrichment) -> ConfigSnapshot {
    ConfigSnapshot {
        global: ResolvedGlobalSettings {
            rspamd_url: "http://127.0.0.1:11333".into(),
            suppression_redis_url: "redis://127.0.0.1:6379".into(),
            scan_enrichment: enrichment,
            ..Default::default()
        },
        inbound_routes: vec![scanning_route()],
        ..Default::default()
    }
}

#[test]
fn enrichment_emits_headers_and_result_row() {
    let r = render(&snap(ScanEnrichment {
        add_headers: true,
        result_stream: "iris.rspamd.results".into(),
    }))
    .unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    // Header stamping helper + all four header names.
    assert!(r.content.contains("function rspamd.stamp"), "stamp helper:\n{}", r.content);
    assert!(r.content.contains("'X-Spam-Score'"), "score header:\n{}", r.content);
    assert!(r.content.contains("'X-Rspamd-Action'"), "action header:\n{}", r.content);
    assert!(r.content.contains("'X-Spam'"), "spam header:\n{}", r.content);
    assert!(r.content.contains("'X-Spam-Status'"), "spam-status header:\n{}", r.content);
    // Result-row stream helper, fail-open (pcall), and the stream name.
    assert!(r.content.contains("function rspamd.record"), "record helper:\n{}", r.content);
    assert!(r.content.contains("XADD', 'iris.rspamd.results'"), "result stream:\n{}", r.content);
    assert!(r.content.contains("rspamd.stamp(msg, verdict)"), "stamp called:\n{}", r.content);
    assert!(r.content.contains("rspamd.record(msg, verdict)"), "record called:\n{}", r.content);
    // Probe headers on the scan request.
    assert!(r.content.contains("req:header('Rcpt'"), "Rcpt probe:\n{}", r.content);
    assert!(r.content.contains("req:header('Deliver-To'"), "Deliver-To probe:\n{}", r.content);
}

#[test]
fn scan_is_fail_open() {
    // The scanner call is wrapped so any transport/scanner error returns a benign
    // verdict instead of rejecting — never block a message on scanner failure.
    let r = render(&snap(ScanEnrichment::default())).unwrap();
    assert!(r.is_valid());
    assert!(r.content.contains("local ok, parsed = pcall(function()"), "fail-open pcall:\n{}", r.content);
    assert!(
        r.content.contains("return { action = 'no action', score = 0.0, symbols = {} }"),
        "benign fallback:\n{}",
        r.content
    );
}

#[test]
fn enrichment_off_adds_nothing_extra() {
    // rspamd configured but enrichment disabled: the scan still runs (tag mode) but
    // no X-Spam headers and no result stream are emitted.
    let r = render(&snap(ScanEnrichment::default())).unwrap();
    assert!(r.is_valid());
    assert!(!r.content.contains("function rspamd.stamp"), "no stamp helper:\n{}", r.content);
    assert!(!r.content.contains("function rspamd.record"), "no record helper:\n{}", r.content);
    assert!(!r.content.contains("X-Spam-Score"), "no headers:\n{}", r.content);
}

#[test]
fn no_rspamd_no_scan_code() {
    let r = render(&ConfigSnapshot::default()).unwrap();
    assert!(!r.content.contains("rspamd.check"));
    assert!(!r.content.contains("X-Spam-Score"));
    assert!(!r.content.contains("checkv2"));
}
