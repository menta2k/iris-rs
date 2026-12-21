//! US4 unit tests: VERP decode, bounce classification, ARF + DMARC parsing.

use iris_core::{
    classification_suppresses, classify_bounce, decode_verp, parse_arf, parse_dmarc_xml,
};

#[test]
fn decodes_verp_return_path() {
    assert_eq!(
        decode_verp("bounce+user=example.com@mail.sender.com").as_deref(),
        Some("user@example.com"),
    );
    assert_eq!(decode_verp("plain@sender.com"), None);
}

#[test]
fn classifies_common_bounces() {
    assert_eq!(classify_bounce("550 5.1.1 user unknown"), "BadMailbox");
    assert_eq!(classify_bounce("552 5.2.2 Mailbox full"), "QuotaIssues");
    assert_eq!(
        classify_bounce("550 5.7.1 message blocked as spam"),
        "SpamBlock"
    );
    assert_eq!(
        classify_bounce("451 4.7.1 greylisted, try again"),
        "Transient"
    );
    assert!(classification_suppresses("BadMailbox"));
    assert!(!classification_suppresses("Transient"));
}

#[test]
fn parses_arf_feedback() {
    let raw =
        "Feedback-Type: abuse\nUser-Agent: SomeFBL/1.0\nOriginal-Rcpt-To: victim@example.com\n";
    let r = parse_arf(raw);
    assert_eq!(r.feedback_type.as_deref(), Some("abuse"));
    assert_eq!(r.original_rcpt.as_deref(), Some("victim@example.com"));
    assert_eq!(r.user_agent.as_deref(), Some("SomeFBL/1.0"));
}

#[test]
fn parses_dmarc_aggregate_report() {
    let xml = r#"<?xml version="1.0"?>
    <feedback>
      <report_metadata>
        <org_name>google.com</org_name>
        <report_id>12345</report_id>
      </report_metadata>
      <policy_published>
        <domain>example.com</domain>
      </policy_published>
      <record>
        <row>
          <source_ip>203.0.113.5</source_ip>
          <count>7</count>
          <policy_evaluated>
            <disposition>none</disposition>
            <dkim>pass</dkim>
            <spf>fail</spf>
          </policy_evaluated>
        </row>
      </record>
    </feedback>"#;
    let report = parse_dmarc_xml(xml).unwrap();
    assert_eq!(report.org_name.as_deref(), Some("google.com"));
    assert_eq!(report.report_id.as_deref(), Some("12345"));
    assert_eq!(report.domain.as_deref(), Some("example.com"));
    assert_eq!(report.records.len(), 1);
    let rec = &report.records[0];
    assert_eq!(rec.source_ip.as_deref(), Some("203.0.113.5"));
    assert_eq!(rec.count, 7);
    assert_eq!(rec.dkim_result.as_deref(), Some("pass"));
    assert_eq!(rec.spf_result.as_deref(), Some("fail"));
}
