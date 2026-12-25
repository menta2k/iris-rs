//! US4 unit tests: VERP decode, bounce classification, ARF + DMARC parsing.
//! 004 US1 unit tests: VERP return-path HMAC authenticator (encode/verify).

use iris_core::{
    classification_suppresses, classify_bounce, decode_verp, encode_verp_return_path, parse_arf,
    parse_dmarc_xml, verify_verp_return_path, VERP_DEFAULT_HMAC_LEN,
};

const SECRET: &[u8] = b"test-verp-secret-value";

#[test]
fn verp_round_trip_recovers_msgid() {
    let msgid = "d1b3c0ffee1234567890abcdef";
    let rp = encode_verp_return_path(msgid, SECRET, "bounce.kumo.cars.bg", VERP_DEFAULT_HMAC_LEN);
    assert!(rp.starts_with("b+"));
    assert!(rp.ends_with("@bounce.kumo.cars.bg"));
    assert_eq!(
        verify_verp_return_path(&rp, SECRET, VERP_DEFAULT_HMAC_LEN).as_deref(),
        Some(msgid),
    );
}

#[test]
fn verp_rejects_tampered_authenticator() {
    // SC-002: a forged/tampered return-path must NOT verify (no suppression).
    let msgid = "abc123";
    let rp = encode_verp_return_path(msgid, SECRET, "bounce.example.com", VERP_DEFAULT_HMAC_LEN);
    // Flip the first hex char of the authenticator.
    let first = rp.as_bytes()[2];
    let repl = if first == b'0' { b'1' } else { b'0' };
    let mut bytes = rp.into_bytes();
    bytes[2] = repl;
    let tampered = String::from_utf8(bytes).unwrap();
    assert_eq!(
        verify_verp_return_path(&tampered, SECRET, VERP_DEFAULT_HMAC_LEN),
        None,
    );
}

#[test]
fn verp_rejects_wrong_secret() {
    let msgid = "abc123";
    let rp = encode_verp_return_path(msgid, SECRET, "bounce.example.com", VERP_DEFAULT_HMAC_LEN);
    assert_eq!(
        verify_verp_return_path(&rp, b"different-secret", VERP_DEFAULT_HMAC_LEN),
        None,
    );
}

#[test]
fn verp_rejects_non_verp_addresses() {
    assert_eq!(
        verify_verp_return_path("plain@example.com", SECRET, VERP_DEFAULT_HMAC_LEN),
        None,
    );
    assert_eq!(
        verify_verp_return_path("bounce+user=d.com@m.com", SECRET, VERP_DEFAULT_HMAC_LEN),
        None,
    );
}

#[test]
fn verp_preserves_msgids_containing_dots() {
    // The authenticator is split by fixed length, so a dotted msgid survives.
    let msgid = "2026.12.23.deadbeef";
    let rp = encode_verp_return_path(msgid, SECRET, "b.example.com", VERP_DEFAULT_HMAC_LEN);
    assert_eq!(
        verify_verp_return_path(&rp, SECRET, VERP_DEFAULT_HMAC_LEN).as_deref(),
        Some(msgid),
    );
}

#[test]
fn verp_honors_hmac_len() {
    let msgid = "lenfixed";
    let rp = encode_verp_return_path(msgid, SECRET, "b.example.com", 24);
    // local part before '@' is "b+" + 24 hex + "." + msgid
    let local = rp.split('@').next().unwrap();
    let auth = &local[2..2 + 24];
    assert_eq!(auth.len(), 24);
    assert!(auth.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        verify_verp_return_path(&rp, SECRET, 24).as_deref(),
        Some(msgid),
    );
}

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
