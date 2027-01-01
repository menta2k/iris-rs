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

/// A minimally-parsed ARF (Abuse Reporting Format) report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArfReport {
    pub feedback_type: Option<String>,
    pub original_rcpt: Option<String>,
    pub user_agent: Option<String>,
    /// The return address of the message, which names it if it is signed.
    pub original_mail_from: Option<String>,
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
                "original-rcpt-to" | "original-rcpt" => {
                    report.original_rcpt = Some(value.trim_matches(['<', '>']).to_string());
                }
                "original-mail-from" => {
                    report.original_mail_from = Some(value.trim_matches(['<', '>']).to_string());
                }
                "user-agent" => report.user_agent = Some(value),
                _ => {}
            }
        }
    }
    report
}

/// Whether a raw message is a feedback-loop complaint (ARF, RFC 5965).
#[must_use]
pub fn is_complaint(raw: &str) -> bool {
    let mut marked = false;
    let mut typed = false;
    for line in raw.lines() {
        let lower = line.to_ascii_lowercase();
        marked |= lower.contains("feedback-report");
        typed |= lower.starts_with("feedback-type:");
    }
    marked && typed
}

/// The most return addresses of one complaint that are checked for a signature.
const MAX_RETURN_PATHS: usize = 16;

/// The return addresses a complaint names for the message it is about: the
/// `Original-Mail-From` of the report and the `Return-Path` of the quoted message.
#[must_use]
pub fn complaint_return_paths(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            let key = key.trim().to_ascii_lowercase();
            (key == "original-mail-from" || key == "return-path")
                .then(|| value.trim().trim_matches(['<', '>']).to_string())
        })
        .filter(|address| address.contains('@'))
        .take(MAX_RETURN_PATHS)
        .collect()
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
        date_begin: None,
        date_end: None,
        policy_p: None,
        policy_pct: None,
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
        ("policy_published", "p") => report.policy_p = Some(text.to_ascii_lowercase()),
        ("policy_published", "pct") => {
            report.policy_pct = text.parse().ok().filter(|pct| (0..=100).contains(pct));
        }
        ("date_range", "begin") => report.date_begin = unix_time(text),
        ("date_range", "end") => report.date_end = unix_time(text),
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

/// Seconds since 1970, as a report gives its period.
fn unix_time(text: &str) -> Option<chrono::DateTime<Utc>> {
    chrono::DateTime::from_timestamp(text.trim().parse().ok()?, 0)
}

// ---------------------------------------------------------------------------
// VERP return-path authenticator (spec 004 US1, FR-001/002/005).
//
// Outbound mail's envelope return-path is rewritten to
// `b+<hmac16>.<msgid>@<bounce_domain>`, where `<hmac16>` is the first `hmac_len`
// hex chars of HMAC-SHA256(key = server VERP secret, msg = kumo message id) and
// `<msgid>` is the kumo message id. On bounce receipt the authenticator is
// recomputed over the embedded msgid and compared in constant time, so a forged
// or tampered return-path never correlates to a message (FR-002, SC-002).
// ---------------------------------------------------------------------------

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Default number of hex chars of the authenticator kept in the return-path.
pub const VERP_DEFAULT_HMAC_LEN: usize = 16;
/// Local-part prefix identifying an iris VERP bounce address.
const VERP_PREFIX: &str = "b+";

/// Compute the full hex HMAC-SHA256 of `msgid` under `secret`.
fn verp_hmac_hex(secret: &[u8], msgid: &str) -> String {
    // HMAC accepts a key of any length; construction cannot fail.
    let mut mac = <Hmac<Sha256>>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(msgid.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Constant-time equality for two byte slices (no early exit on mismatch).
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Build the VERP return-path for an outbound message (FR-001).
///
/// `hmac_len` is clamped to the 8..=64 hex-char range; pass
/// [`VERP_DEFAULT_HMAC_LEN`] for the default.
#[must_use]
pub fn encode_verp_return_path(
    msgid: &str,
    secret: &[u8],
    bounce_domain: &str,
    hmac_len: usize,
) -> String {
    let n = hmac_len.clamp(8, 64);
    let full = verp_hmac_hex(secret, msgid);
    let auth = &full[..n.min(full.len())];
    format!("{VERP_PREFIX}{auth}.{msgid}@{bounce_domain}")
}

/// Recognises return addresses that Iris signed.
#[derive(Clone)]
pub struct VerpKey {
    secret: String,
    hmac_len: usize,
}

impl std::fmt::Debug for VerpKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VerpKey").finish_non_exhaustive()
    }
}

impl VerpKey {
    #[must_use]
    pub fn new(secret: impl Into<String>, hmac_len: usize) -> Self {
        Self {
            secret: secret.into(),
            hmac_len,
        }
    }

    /// The message a return address belongs to. `None` unless the signature is right.
    #[must_use]
    pub fn message_id(&self, return_path: &str) -> Option<String> {
        verify_verp_return_path(return_path, self.secret.as_bytes(), self.hmac_len)
    }
}

/// Verify a received VERP return-path and recover the originating message id
/// (FR-005). Returns `None` when the address is not an iris VERP address or the
/// authenticator does not verify (forged/tampered — FR-002, SC-002).
#[must_use]
pub fn verify_verp_return_path(
    return_path: &str,
    secret: &[u8],
    hmac_len: usize,
) -> Option<String> {
    let n = hmac_len.clamp(8, 64);
    let local = return_path.split('@').next()?;
    let rest = local.strip_prefix(VERP_PREFIX)?;
    // Authenticator is exactly `n` hex chars, then `.`, then the msgid (which may
    // itself contain dots — split by the fixed authenticator length, not on `.`).
    // `get`, because the address may hold multibyte characters.
    let auth = rest.get(..n)?;
    let msgid = rest.get(n..)?.strip_prefix('.')?;
    if msgid.is_empty() {
        return None;
    }
    let expected = verp_hmac_hex(secret, msgid);
    let expected_auth = expected.get(..n)?;
    if ct_eq(auth.as_bytes(), expected_auth.as_bytes()) {
        Some(msgid.to_string())
    } else {
        None
    }
}

/// Recover the failed recipient from a DSN body's `Final-Recipient` (or
/// `Original-Recipient`) header (spec 004 US1). The header value is
/// `<addr-type>; <address>`, e.g. `rfc822; user@example.com`. Returns `None`
/// when absent — the HMAC VERP address encodes the message id, not the
/// recipient, so the failed address is recovered from the bounce body.
#[must_use]
pub fn parse_final_recipient(raw: &str) -> Option<String> {
    for line in raw.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("final-recipient:") || lower.starts_with("original-recipient:") {
            let value = line.split_once(':')?.1;
            // Strip the optional "<addr-type>;" prefix.
            let addr = value.rsplit(';').next().unwrap_or(value).trim();
            let addr = addr.trim_matches(|c| c == '<' || c == '>').trim();
            if addr.contains('@') {
                return Some(addr.to_string());
            }
        }
    }
    None
}

/// Unpack a DMARC report attachment: gzip, zip or already XML, up to a size limit.
///
/// # Errors
/// A validation error if it cannot be unpacked or is too large.
pub fn decompress_report(bytes: &[u8]) -> Result<String, crate::error::DomainError> {
    crate::dmarc_mail::inflate_report(bytes)
}
