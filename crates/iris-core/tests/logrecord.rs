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
fn captures_message_size() {
    let base = json!({ "type": "Reception", "id": "s-1", "size": 20_480 });
    assert_eq!(parse_record(&base).unwrap().size_bytes, Some(20_480));

    // `size_bytes` is accepted as an alias.
    let alias = json!({ "type": "Reception", "id": "s-2", "size_bytes": 512 });
    assert_eq!(parse_record(&alias).unwrap().size_bytes, Some(512));

    // Absent or negative size → None.
    let none = json!({ "type": "Reception", "id": "s-3" });
    assert_eq!(parse_record(&none).unwrap().size_bytes, None);
    let neg = json!({ "type": "Reception", "id": "s-4", "size": -5 });
    assert_eq!(parse_record(&neg).unwrap().size_bytes, None);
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

/// KumoMTA strips the enhanced status code out of `content` and reports it on
/// its own; without it the cause of a bounce is lost (spec 009 D11).
#[test]
fn enhanced_status_code_is_kept_in_the_response() {
    let mut v = json!({
        "type": "Bounce", "id": "e-1", "recipient": "a@b.c",
        "response": {
            "code": 550, "content": "user unknown",
            "enhanced_code": { "class": 5, "subject": 1, "detail": 1 }
        }
    });
    let r = parse_record(&v).unwrap();
    assert_eq!(r.response.as_deref(), Some("550 5.1.1 user unknown"));

    v["response"]["content"] = json!("5.1.1 user unknown");
    let r = parse_record(&v).unwrap();
    assert_eq!(r.response.as_deref(), Some("550 5.1.1 user unknown"));

    v["response"]["enhanced_code"] = json!(null);
    v["response"]["content"] = json!("user unknown");
    let r = parse_record(&v).unwrap();
    assert_eq!(r.response.as_deref(), Some("550 user unknown"));
}

/// Spec 037: KumoMTA's record of a refusal has neither an id nor the recipient. For mail
/// that Iris refused because its domain does not exist, both are taken from what there is,
/// so that every such refusal is listed and can be found.
#[test]
fn a_refusal_for_a_missing_domain_gets_an_id_and_its_recipient() {
    let refusal = |text: &str, at: &str| {
        json!({
            "type": "Rejection", "id": "", "sender": "", "recipient": "", "queue": "",
            "response": { "code": 550, "enhanced_code": { "class": 5, "subject": 1, "detail": 2 },
                          "content": text, "command": "DATA" },
            "event_time": at, "timestamp": 1_798_646_382,
            "session_id": "76b473e9-ce83-4f13-80b9-dcc57bef6f8a",
        })
    };
    let text = "iris: domain gone.test does not exist: <Joe@Gone.test>";
    let first = parse_record(&refusal(text, "2026-12-30T15:59:42.753466599Z")).unwrap();
    assert_eq!(first.recipient.as_deref(), Some("Joe@Gone.test"));
    assert_eq!(first.domain.as_deref(), Some("gone.test"));
    assert!(
        first.kumo_id.starts_with("refused-76b473e9"),
        "{}",
        first.kumo_id
    );
    // Two recipients of one connection are two refusals.
    let second = parse_record(&refusal(text, "2026-12-30T15:59:42.753999999Z")).unwrap();
    assert_ne!(first.kumo_id, second.kumo_id);
    // The same record delivered twice is one.
    let again = parse_record(&refusal(text, "2026-12-30T15:59:42.753466599Z")).unwrap();
    assert_eq!(first.kumo_id, again.kumo_id);

    // Other refusals stay as they were.
    let other = parse_record(&refusal("recipient is suppressed", "2026-12-30T15:59:42Z")).unwrap();
    assert_eq!(
        (other.kumo_id.as_str(), other.recipient.as_deref()),
        ("", Some(""))
    );
    // What is in the angle brackets is taken only if it is an address of that domain.
    let odd = "iris: domain gone.test does not exist: <joe@else.test>";
    let odd = parse_record(&refusal(odd, "2026-12-30T15:59:42Z")).unwrap();
    assert_eq!(odd.recipient.as_deref(), Some(""));
    assert_eq!(odd.domain.as_deref(), Some("gone.test"));
}

/// Spec 042: mail of an inbound route stayed here, whatever server took it.
#[test]
fn mail_of_an_inbound_route_is_own_mail() {
    let record = |queue: &str| {
        serde_json::json!({
            "type": "Delivery", "id": "m1", "recipient": "anna@gmail.com", "queue": queue,
            "site": "unspecified->mx_list:10.0.0.5@smtp_client",
            "peer_address": { "name": "10.0.0.5", "addr": "10.0.0.5" },
        })
    };
    let own = iris_core::parse_record(&record("iris_route_0")).unwrap();
    assert_eq!(own.provider.as_deref(), Some("internal"));
    let sent = iris_core::parse_record(&record("gmail.com")).unwrap();
    assert_ne!(sent.provider.as_deref(), Some("internal"));
}
