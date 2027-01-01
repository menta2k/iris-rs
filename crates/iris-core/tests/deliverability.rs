//! US4 unit tests: VERP decode, bounce classification, ARF + DMARC parsing.
//! 004 US1 unit tests: VERP return-path HMAC authenticator (encode/verify).

use iris_core::{
    bounce_fault, classify_bounce, decode_verp, dsn_failure_text, encode_verp_return_path,
    parse_arf, parse_dmarc_xml, verify_verp_return_path, BounceFault, VERP_DEFAULT_HMAC_LEN,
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
}

/// Spec 009 FR-018: only the recipient's own fault suppresses at once.
#[test]
fn bounce_fault_is_decided_by_real_provider_responses() {
    use BounceFault::{Recipient, Sender, Unclear};
    let cases = [
        // Gmail
        ("550 5.1.1 The email account that you tried to reach does not exist. Please try double-checking the recipient's email address for typos or unnecessary spaces. For more information, go to https://support.google.com/mail/?p=NoSuchUser", Recipient),
        ("550 5.2.1 The email account that you tried to reach is disabled. https://support.google.com/mail/?p=DisabledUser", Recipient),
        ("552 5.2.2 The email account that you tried to reach is over quota and inactive.", Unclear),
        ("550 5.7.1 [192.0.2.1] Our system has detected that this message is likely unsolicited mail.", Sender),
        ("550 5.7.26 This mail has been blocked because the sender is unauthenticated.", Sender),
        // Microsoft
        ("550 5.5.0 Requested action not taken: mailbox unavailable (S2017062302).", Recipient),
        ("550 5.1.10 RESOLVER.ADR.RecipientNotFound; Recipient x@contoso.com not found by SMTP address lookup", Recipient),
        ("550 5.7.1 Unfortunately, messages from [192.0.2.1] weren't sent. Please contact your Internet service provider since part of their network is on our block list (S3140).", Sender),
        ("550 5.7.606 Access denied, banned sending IP [192.0.2.1]", Sender),
        ("550 5.4.1 Recipient address rejected: Access denied. AS(201806281)", Unclear),
        // Yahoo
        ("554 delivery error: dd This user doesn't have a yahoo.com account (nobody@yahoo.com) [0]", Recipient),
        ("553 5.7.1 [BL21] Connections will not be accepted from 192.0.2.1, because the ip is in Spamhaus's list", Sender),
        // Postfix and Exim
        ("550 5.1.1 <nobody@example.com>: Recipient address rejected: User unknown in local recipient table", Recipient),
        ("550 5.1.2 Bad destination system address", Recipient),
        ("550 5.4.4 Host or domain name not found. Name service error for name=nope.example type=MX: Host not found", Recipient),
        ("554 5.7.1 Service unavailable; Client host [192.0.2.1] blocked using zen.spamhaus.org", Sender),
        ("550 No such user here", Recipient),
        ("550 5.1.8 <me@mine.example>: Sender address rejected: Domain not found", Sender),
        ("554 5.6.0 Message contains invalid header", Unclear),
        ("550 administrative prohibition", Unclear),
        ("", Unclear),
        // About our sending host or domain, although the words look familiar.
        (
            "550 Reverse DNS for 203.0.113.5 does not exist",
            Unclear,
        ),
        ("553 sender domain does not exist", Unclear),
        ("550 Sender address rejected: Domain not found", Unclear),
        // A blocklist phrase wins over a recipient code.
        ("550 5.1.1 rejected, listed on a blocklist", Sender),
        // No code, and the phrases disagree.
        ("550 no such user, or your message was blocked as spam", Unclear),
        // Addresses must not be read as reasons, nor IPs as status codes.
        ("550 5.1.1 <spam@blocked.example>: user unknown", Recipient),
        ("550 5.1.1.7 refused", Unclear),
        // Codes glued to the reply code, and temporary codes that became final.
        ("550-5.1.1 The account does not exist", Recipient),
        ("451 4.7.1 greylisted, try again", Sender),
        ("451 4.1.1 mailbox temporarily unavailable", Unclear),
    ];
    for (text, want) in cases {
        assert_eq!(bounce_fault(text), want, "{text}");
    }
}

#[test]
fn dsn_failure_text_reads_only_the_status_fields() {
    let raw = "Subject: Undeliverable\r\n\r\nYour message with version 5.1.1 of the user unknown report was spam.\r\n\r\n\
               Final-Recipient: rfc822; full@example.com\r\nStatus: 5.2.2\r\n\
               Diagnostic-Code: smtp; 552 5.2.2 The mailbox\r\n is over quota\r\nLast-Attempt-Date: today\r\n";
    let text = dsn_failure_text(raw);
    assert_eq!(text, "5.2.2 smtp; 552 5.2.2 The mailbox is over quota");
    assert_eq!(bounce_fault(&text), BounceFault::Unclear);
    assert_eq!(dsn_failure_text("no status here, 5.1.1 user unknown"), "");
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
        <date_range><begin>1704067200</begin><end>1704153600</end></date_range>
      </report_metadata>
      <policy_published>
        <domain>example.com</domain>
        <p>quarantine</p>
        <pct>50</pct>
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
    assert_eq!(report.policy_p.as_deref(), Some("quarantine"));
    assert_eq!(report.policy_pct, Some(50));
    let day = |at: Option<chrono::DateTime<chrono::Utc>>| at.map(|d| d.to_rfc3339());
    assert_eq!(
        day(report.date_begin).as_deref(),
        Some("2024-01-01T00:00:00+00:00")
    );
    assert_eq!(
        day(report.date_end).as_deref(),
        Some("2024-01-02T00:00:00+00:00")
    );
    assert_eq!(report.records.len(), 1);
    let rec = &report.records[0];
    assert_eq!(rec.source_ip.as_deref(), Some("203.0.113.5"));
    assert_eq!(rec.count, 7);
    assert_eq!(rec.dkim_result.as_deref(), Some("pass"));
    assert_eq!(rec.spf_result.as_deref(), Some("fail"));
}

/// Anyone can send to the bounce domain, with any address.
#[test]
fn a_return_path_with_multibyte_characters_is_refused() {
    let path = format!("b+{}é.x@bounce.example.com", "a".repeat(15));
    let refused = iris_core::verify_verp_return_path(&path, b"secret", 16);
    assert_eq!(refused, None);
}
