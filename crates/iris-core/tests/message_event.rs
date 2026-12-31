//! Spec 012: which records are results, what identifies an event, and its time.

use chrono::{Duration, Utc};
use iris_core::message_event::{
    event_key, is_final, message_created_at, EntryKind, MessageQuery, StorageEstimate,
};
use iris_core::parse_record;
use serde_json::json;

/// As written by KumoMTA 2026.12.14.
fn attempt(number: i64, event_time: &str) -> serde_json::Value {
    json!({
        "type": "TransientFailure", "id": "aa2d2f06a18211ef8d6b0242ac110002",
        "sender": "s@our.test", "recipient": "b@bad.test", "queue": "bulk@bad.test",
        "site": "vmta-a->mx.bad.test@smtp_client", "size": 312,
        "response": {"code": 451, "enhanced_code": {"class": 4, "subject": 7, "detail": 1},
                     "content": "try later", "command": null},
        "peer_address": {"name": "mx.bad.test.", "addr": "127.0.0.9"},
        "timestamp": 1_798_329_600, "event_time": event_time,
        "num_attempts": number, "egress_source": "vmta-a", "nodeid": "n-1", "meta": {}
    })
}

#[test]
fn only_the_end_of_a_message_is_final() {
    for kind in [
        "Delivery",
        "Bounce",
        "Expiration",
        "AdminBounce",
        "OOB",
        "Feedback",
        "New",
    ] {
        assert!(is_final(kind), "{kind}");
    }
    for kind in [
        "Reception",
        "TransientFailure",
        "Delayed",
        "AdminRebind",
        "XferOut",
        "XferIn",
    ] {
        assert!(!is_final(kind), "{kind}");
    }
}

#[test]
fn an_event_is_identified_by_its_content() {
    let first = attempt(0, "2026-12-26T12:00:00.100000000Z");
    let reordered: serde_json::Value = serde_json::from_str(
        &first
            .to_string()
            .replacen('{', "{\"zz\":1,", 1)
            .replace("\"zz\":1,", ""),
    )
    .unwrap();
    assert_eq!(event_key(&first), event_key(&reordered));
    assert_eq!(event_key(&first).len(), 32);
    let second = attempt(1, "2026-12-26T12:00:00.200000000Z");
    assert_ne!(event_key(&first), event_key(&second), "same id and second");
    assert_ne!(event_key(&json!(["ab"])), event_key(&json!(["a", "b"])));
}

#[test]
fn a_record_has_its_precise_time_attempt_peer_and_node() {
    let r = parse_record(&attempt(2, "2026-12-26T12:00:00.123456789Z")).unwrap();
    assert_eq!(r.occurred_at.timestamp_subsec_micros(), 123_456);
    assert_eq!(r.attempt, Some(2));
    assert_eq!(r.peer.as_deref(), Some("mx.bad.test"));
    assert_eq!(r.queue.as_deref(), Some("bulk@bad.test"));
    assert_eq!(r.node.as_deref(), Some("n-1"));

    let old = json!({"type": "Delivery", "id": "x", "timestamp": 1_798_329_600,
                     "peer_address": null, "event_time": "garbage"});
    let r = parse_record(&old).unwrap();
    assert_eq!(r.occurred_at.timestamp(), 1_798_329_600);
    assert_eq!((r.attempt, r.peer), (None, None));
}

#[test]
fn the_message_id_tells_when_it_was_received() {
    let at = message_created_at("aa2d2f06a18211ef8d6b0242ac110002").unwrap();
    assert_eq!(at.format("%Y-%m").to_string(), "2024-11");
    assert_eq!(message_created_at("k1"), None);
    assert_eq!(
        message_created_at("11111111-1111-4111-8111-111111111111"),
        None
    );
}

fn query() -> MessageQuery {
    MessageQuery {
        recipient: Some(" A@b.c ".into()),
        sender: None,
        message_id: None,
        from: Utc::now() - Duration::days(7),
        to: Utc::now(),
        page: 1,
        page_size: 50,
        filters: Default::default(),
    }
}

#[test]
fn a_search_must_be_selective() {
    assert_eq!(
        query().checked().unwrap().recipient.as_deref(),
        Some("A@b.c")
    );
    let bad = [
        MessageQuery {
            recipient: Some("  ".into()),
            ..query()
        },
        MessageQuery {
            recipient: Some("a\0".into()),
            ..query()
        },
        MessageQuery {
            from: Utc::now() - Duration::days(91),
            ..query()
        },
        MessageQuery {
            from: Utc::now() + Duration::days(1),
            ..query()
        },
        MessageQuery {
            page: 21,
            ..query()
        },
    ];
    for q in bad {
        assert!(q.clone().checked().is_err(), "{q:?}");
    }
}

#[test]
fn entries_are_classified() {
    assert_eq!(EntryKind::of("Reception"), EntryKind::Reception);
    assert_eq!(EntryKind::of("TransientFailure"), EntryKind::Attempt);
    assert_eq!(EntryKind::of("Delivery"), EntryKind::Result);
    assert_eq!(EntryKind::of("OOB"), EntryKind::BounceMessage);
    assert_eq!(EntryKind::of("AdminRebind"), EntryKind::Other);
}

#[test]
fn the_estimate_is_messages_times_size() {
    let e = StorageEstimate::new(1_000, Some(30), 0);
    assert_eq!(e.bytes_per_day_min, 1_000 * e.bytes_per_event);
    assert_eq!(e.bytes_per_day_max, 3 * e.bytes_per_day_min);
}

#[test]
fn the_original_sender_wins_over_the_return_address() {
    let record = |meta| {
        let r = serde_json::json!({ "id": "m", "sender": "b+1.m@bounce.test", "meta": meta });
        iris_core::parse_record(&r).unwrap().sender.unwrap()
    };
    let kept = record(serde_json::json!({ "iris_sender": "news@our.test" }));
    assert_eq!(kept, "news@our.test");
    assert_eq!(record(serde_json::json!({})), "b+1.m@bounce.test");
}
