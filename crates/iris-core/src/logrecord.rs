//! Parse a KumoMTA structured JSON log record into a [`NewMailRecord`]
//! (spec FR-038/FR-039). Pure, deterministic, and total: missing optional
//! fields map to `None` rather than failing, but a record with no usable id is
//! rejected so it can be dead-lettered rather than silently dropped.

use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;

use crate::cause::OWN_DOMAIN_REFUSAL;
use crate::error::{DomainError, DomainResult};
use crate::provider::Provider;
use crate::repo::NewMailRecord;

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Extract a human-readable SMTP response from either a `response` object
/// (`{ code, content, enhanced_code }`) or a plain string.
fn response_text(v: &Value) -> Option<String> {
    match v.get("response") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Object(_)) => {
            let r = &v["response"];
            let code = r.get("code").and_then(Value::as_i64);
            let content = r.get("content").and_then(Value::as_str).unwrap_or("");
            // KumoMTA moves the enhanced code out of `content` into its own field.
            let enhanced = enhanced_code(&r["enhanced_code"]).filter(|e| !content.starts_with(e));
            let parts = [
                code.map(|c| c.to_string()),
                enhanced,
                Some(content.to_string()),
            ];
            Some(
                parts
                    .into_iter()
                    .flatten()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        }
        _ => None,
    }
}

/// `{ class, subject, detail }` as `5.1.1`.
fn enhanced_code(v: &Value) -> Option<String> {
    let part = |key: &str| v.get(key).and_then(Value::as_u64);
    Some(format!(
        "{}.{}.{}",
        part("class")?,
        part("subject")?,
        part("detail")?
    ))
}

/// `event_time` is precise; `timestamp` only has seconds, in which several things can
/// happen to a message.
fn parse_timestamp(v: &Value) -> Option<DateTime<Utc>> {
    let precise = str_field(v, "event_time").and_then(|s| DateTime::parse_from_rfc3339(&s).ok());
    if let Some(at) = precise {
        return Some(at.with_timezone(&Utc));
    }
    match v.get("timestamp").or_else(|| v.get("occurred_at")) {
        Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&Utc)),
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|secs| Utc.timestamp_opt(secs, 0).single()),
        _ => None,
    }
}

/// What Iris knows about mail it refused because the domain does not exist (spec 037).
struct OwnRefusal {
    id: String,
    domain: String,
    recipient: Option<String>,
}

/// KumoMTA's record of a refusal has no id and no recipient. For our own refusal of a
/// domain, an id is made from the connection and the moment, so that each one is kept,
/// and the recipient is read from the answer, which ends with it in angle brackets.
fn own_refusal(v: &Value, kind: &str, id: &str, response: Option<&str>) -> Option<OwnRefusal> {
    if kind != "Rejection" || !id.is_empty() {
        return None;
    }
    let text = response?;
    let rest = &text[text.find(OWN_DOMAIN_REFUSAL)? + OWN_DOMAIN_REFUSAL.len()..];
    let domain = rest.split_whitespace().next()?.to_lowercase();
    let session = str_field(v, "session_id").filter(|s| !s.is_empty())?;
    let moment = str_field(v, "event_time").or_else(|| v.get("timestamp").map(Value::to_string))?;
    let suffix = format!("@{domain}");
    let recipient = rest
        .rsplit_once('<')
        .and_then(|(_, tail)| tail.strip_suffix('>'))
        .filter(|address| address.to_lowercase().ends_with(&suffix))
        .map(str::to_string);
    Some(OwnRefusal {
        id: format!("refused-{session}-{moment}"),
        domain,
        recipient,
    })
}

/// Parse one KumoMTA log record. Returns a validation error if it has no id.
///
/// # Errors
/// [`DomainError::validation`] when the record lacks an `id`/`kumo_id`.
pub fn parse_record(v: &Value) -> DomainResult<NewMailRecord> {
    let kumo_id = str_field(v, "id")
        .or_else(|| str_field(v, "kumo_id"))
        .ok_or_else(|| DomainError::validation("log record missing id"))?;

    let kind = str_field(v, "type")
        .or_else(|| str_field(v, "kind"))
        .unwrap_or_else(|| "unknown".to_string());

    let domain = str_field(v, "domain").or_else(|| {
        str_field(v, "recipient").and_then(|r| r.split('@').nth(1).map(str::to_string))
    });
    let peer = v
        .get("peer_address")
        .and_then(|p| str_field(p, "name"))
        .map(|name| name.trim_end_matches('.').to_lowercase())
        .filter(|name| !name.is_empty());
    // On arrival the other side is the client.
    let server = peer
        .as_deref()
        .filter(|_| !matches!(kind.as_str(), "Reception" | "Rejection"));
    let site = str_field(v, "site");
    let queue = str_field(v, "queue");
    // Mail of an inbound route stayed here, whatever server it was handed to.
    let provider = if queue.as_deref().is_some_and(crate::lmtp::is_route_queue) {
        Provider::internal()
    } else {
        Provider::of(server, site.as_deref(), domain.as_deref())
    };

    let response = response_text(v);
    let refused = own_refusal(v, &kind, &kumo_id, response.as_deref());
    let (kumo_id, recipient, domain) = match refused {
        Some(r) => (
            r.id,
            r.recipient.or_else(|| str_field(v, "recipient")),
            Some(r.domain),
        ),
        None => (kumo_id, str_field(v, "recipient"), domain),
    };

    Ok(NewMailRecord {
        kumo_id,
        kind,
        recipient,
        // With signed return addresses the policy records the sender as it was.
        sender: v
            .get("meta")
            .and_then(|m| str_field(m, "iris_sender"))
            .or_else(|| str_field(v, "sender")),
        from_header: str_field(v, "from_header").or_else(|| {
            v.get("headers")
                .and_then(|h| h.get("From"))
                .and_then(Value::as_str)
                .map(str::to_string)
        }),
        domain,
        mailclass: str_field(v, "mailclass").or_else(|| str_field(v, "queue")),
        classification: str_field(v, "bounce_classification")
            .or_else(|| str_field(v, "classification")),
        egress_source: str_field(v, "egress_source"),
        diagnostic: str_field(v, "diagnostic").or_else(|| str_field(v, "diag")),
        response,
        next_attempt: v
            .get("next_attempt")
            .and_then(|_| parse_at(v, "next_attempt")),
        occurred_at: parse_timestamp(v).unwrap_or_else(Utc::now),
        // KumoMTA reports the message size as `size` (bytes); accept `size_bytes`
        // as an alias. Non-negative only.
        size_bytes: v
            .get("size")
            .or_else(|| v.get("size_bytes"))
            .and_then(Value::as_i64)
            .filter(|&n| n >= 0),
        attempt: v
            .get("num_attempts")
            .and_then(Value::as_i64)
            .and_then(|n| i32::try_from(n).ok())
            .filter(|&n| n >= 0),
        provider: Some(provider.key().into()),
        peer,
        queue: str_field(v, "queue"),
        node: str_field(v, "nodeid"),
        // The policy notes it, also if no rule matched.
        routing_rule: v.get("meta").and_then(|m| str_field(m, "iris_rule")),
        // Judged when it is stored.
        cause: None,
        facts: crate::message_facts::MessageFacts::of(v),
    })
}

fn parse_at(v: &Value, key: &str) -> Option<DateTime<Utc>> {
    match v.get(key) {
        Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&Utc)),
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|secs| Utc.timestamp_opt(secs, 0).single()),
        _ => None,
    }
}

/// Whether a message was given up after its time in the queue ran out.
#[must_use]
pub fn is_expiration(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("expiration")
}

/// Whether a record is a successful delivery.
#[must_use]
pub fn is_delivery(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("delivery")
}

/// Whether a record is a permanent failure. Whether it also suppresses depends
/// on its cause, see [`crate::bounce_fault()`]. KumoMTA uses `Bounce` for permanent and `TransientFailure`
/// for temporary failures.
#[must_use]
pub fn is_hard_bounce(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("bounce") || kind.eq_ignore_ascii_case("permfail")
}
