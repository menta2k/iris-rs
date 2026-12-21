//! Unit tests for KumoMTA log-record parsing + hard-bounce detection (US3).

use iris_core::{is_hard_bounce, parse_record};
use serde_json::json;

#[test]
fn parses_a_delivery_record() {
    let v = json!({
        "type": "Delivery",
        "id": "abc-123",
        "sender": "news@example.com",
        "recipient": "user@gmail.com",
        "egress_source": "vmta-1",
        "response": { "code": 250, "content": "OK" },
        "timestamp": "2026-01-02T03:04:05Z"
    });
    let r = parse_record(&v).unwrap();
    assert_eq!(r.kumo_id, "abc-123");
    assert_eq!(r.kind, "Delivery");
    assert_eq!(r.recipient.as_deref(), Some("user@gmail.com"));
    assert_eq!(
        r.domain.as_deref(),
        Some("gmail.com"),
        "domain derived from recipient"
    );
    assert_eq!(r.response.as_deref(), Some("250 OK"));
    assert_eq!(r.egress_source.as_deref(), Some("vmta-1"));
    assert_eq!(r.occurred_at.to_rfc3339(), "2026-01-02T03:04:05+00:00");
}

#[test]
fn parses_a_bounce_with_classification() {
    let v = json!({
        "type": "Bounce",
        "id": "b-9",
        "recipient": "nobody@bad.example",
        "bounce_classification": "BadMailbox",
        "response": "550 5.1.1 user unknown"
    });
    let r = parse_record(&v).unwrap();
    assert_eq!(r.classification.as_deref(), Some("BadMailbox"));
    assert_eq!(r.response.as_deref(), Some("550 5.1.1 user unknown"));
    assert!(is_hard_bounce(&r.kind));
}

#[test]
fn transient_failure_is_not_a_hard_bounce() {
    assert!(!is_hard_bounce("TransientFailure"));
    assert!(is_hard_bounce("bounce"));
    assert!(is_hard_bounce("Bounce"));
}

#[test]
fn unix_timestamp_is_accepted() {
    let v = json!({ "type": "Reception", "id": "x", "timestamp": 1_767_326_645 });
    let r = parse_record(&v).unwrap();
    assert_eq!(r.occurred_at.timestamp(), 1_767_326_645);
}

#[test]
fn record_without_id_is_rejected() {
    let v = json!({ "type": "Delivery", "recipient": "a@b.c" });
    assert!(parse_record(&v).is_err());
}
