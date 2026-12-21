//! Pure parsing helpers for the deliverability domain (US4): VERP decoding,
//! bounce classification, ARF (feedback) parsing, and DMARC aggregate-report
//! parsing. No I/O — exercised directly by unit tests.

use crate::entity::{DmarcRecord, DmarcReport};
use chrono::Utc;
use uuid::Uuid;

/// Decode a VERP return-path local part of the form
/// `bounce+<local>=<domain>@…` back into the original recipient address.
/// Returns `None` if the address isn't VERP-encoded.
#[must_use]
pub fn decode_verp(return_path: &str) -> Option<String> {
    let local = return_path.split('@').next()?;
    // Common KumoMTA/GreenArrow shape: "<prefix>+<user>=<domain>".
    let after_plus = local.split_once('+')?.1;
    let (user, domain) = after_plus.split_once('=')?;
    if user.is_empty() || domain.is_empty() {
        return None;
    }
    Some(format!("{user}@{domain}"))
}

/// Classify a bounce from its SMTP diagnostic/response text. Returns a coarse
/// classification string matching the original iris taxonomy.
#[must_use]
pub fn classify_bounce(text: &str) -> &'static str {
    let t = text.to_ascii_lowercase();
    if t.contains("5.1.1")
        || t.contains("user unknown")
        || t.contains("no such user")
        || t.contains("does not exist")
    {
        "BadMailbox"
    } else if t.contains("5.2.2") || t.contains("quota") || t.contains("mailbox full") {
        "QuotaIssues"
    } else if t.contains("spam")
        || t.contains("blocked")
        || t.contains("blacklist")
        || t.contains("5.7.1")
    {
        "SpamBlock"
    } else if t.contains("4.") || t.contains("timed out") || t.contains("temporar") {
        "Transient"
    } else if t.starts_with("5") || t.contains("5.") {
        "BadDomain"
    } else {
        "Unknown"
    }
}

/// Whether a classification should trigger auto-suppression of the recipient.
#[must_use]
pub fn classification_suppresses(classification: &str) -> bool {
    matches!(classification, "BadMailbox" | "BadDomain" | "SpamBlock")
}

/// A minimally-parsed ARF (Abuse Reporting Format) report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArfReport {
    pub feedback_type: Option<String>,
    pub original_rcpt: Option<String>,
    pub user_agent: Option<String>,
}

/// Parse the `message/feedback-report` fields out of an ARF body (header-style
/// `Key: value` lines). Tolerant of surrounding MIME parts.
#[must_use]
pub fn parse_arf(raw: &str) -> ArfReport {
    let mut report = ArfReport::default();
    for line in raw.lines() {
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim().to_string();
            match key.trim().to_ascii_lowercase().as_str() {
                "feedback-type" => report.feedback_type = Some(value),
                "original-rcpt-to" | "original-rcpt" => report.original_rcpt = Some(value),
                "user-agent" => report.user_agent = Some(value),
                _ => {}
            }
        }
    }
    report
}

/// Parse a DMARC aggregate report (RUA XML). Best-effort: extracts the report
/// metadata header and each `<record>` row. Returns an error only if the XML is
/// not well-formed.
///
/// # Errors
/// Propagates XML parse errors.
pub fn parse_dmarc_xml(xml: &str) -> Result<DmarcReport, crate::error::DomainError> {
    use quick_xml::events::Event;
    use quick_xml::Reader;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut report = DmarcReport {
        id: Uuid::new_v4(),
        org_name: None,
        report_id: None,
        domain: None,
        received_at: Utc::now(),
        records: Vec::new(),
    };

    // Lightweight state machine over the known element paths.
    let mut path: Vec<String> = Vec::new();
    let mut cur_record: Option<DmarcRecord> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                path.push(name.clone());
                if name == "record" {
                    cur_record = Some(DmarcRecord {
                        source_ip: None,
                        count: 0,
                        disposition: None,
                        dkim_result: None,
                        spf_result: None,
                    });
                }
            }
            Ok(Event::End(e)) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if name == "record" {
                    if let Some(r) = cur_record.take() {
                        report.records.push(r);
                    }
                }
                path.pop();
            }
            Ok(Event::Text(t)) => {
                let text = t.unescape().unwrap_or_default().to_string();
                if text.is_empty() {
                    continue;
                }
                apply_dmarc_field(&path, &text, &mut report, cur_record.as_mut());
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(crate::error::DomainError::validation(format!(
                    "dmarc xml: {e}"
                )))
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(report)
}

fn apply_dmarc_field(
    path: &[String],
    text: &str,
    report: &mut DmarcReport,
    record: Option<&mut DmarcRecord>,
) {
    let leaf = path.last().map(String::as_str).unwrap_or("");
    let parent = path.iter().rev().nth(1).map(String::as_str).unwrap_or("");

    match (parent, leaf) {
        ("report_metadata", "org_name") => report.org_name = Some(text.to_string()),
        ("report_metadata", "report_id") => report.report_id = Some(text.to_string()),
        ("policy_published", "domain") => report.domain = Some(text.to_string()),
        _ => {}
    }
    if let Some(r) = record {
        match (parent, leaf) {
            ("row", "source_ip") => r.source_ip = Some(text.to_string()),
            ("row", "count") => r.count = text.parse().unwrap_or(0),
            ("policy_evaluated", "disposition") => r.disposition = Some(text.to_string()),
            ("policy_evaluated", "dkim") => r.dkim_result = Some(text.to_string()),
            ("policy_evaluated", "spf") => r.spf_result = Some(text.to_string()),
            _ => {}
        }
    }
}

/// Decompress a DMARC report attachment: gzip (magic `1f 8b`) is inflated,
/// otherwise the bytes are assumed to already be XML. (ZIP support is deferred.)
///
/// # Errors
/// Returns a validation error if gzip decompression fails.
pub fn decompress_report(bytes: &[u8]) -> Result<String, crate::error::DomainError> {
    use std::io::Read;
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut d = flate2::read::GzDecoder::new(bytes);
        let mut out = String::new();
        d.read_to_string(&mut out)
            .map_err(|e| crate::error::DomainError::validation(format!("gunzip: {e}")))?;
        Ok(out)
    } else {
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}
