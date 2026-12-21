//! T007 — ack-gating rule (research D2). No Redis needed: this is the pure
//! "ack only what persisted" decision that the ingest workers build on.

use iris_redis::ackgate::{ids_to_ack, ids_to_ack_results};

#[test]
fn acks_only_persisted_entries() {
    let outcomes = vec![
        ("1-0".to_string(), true),
        ("1-1".to_string(), false), // Postgres write failed → stays pending
        ("1-2".to_string(), true),
    ];
    assert_eq!(ids_to_ack(&outcomes), vec!["1-0", "1-2"]);
}

#[test]
fn nothing_acked_when_all_fail() {
    // Postgres fully down: every entry fails ⇒ nothing is acked, so the whole
    // batch remains buffered in the PEL for redelivery.
    let outcomes = vec![("2-0".to_string(), false), ("2-1".to_string(), false)];
    assert!(ids_to_ack(&outcomes).is_empty());
}

#[test]
fn everything_acked_when_all_succeed() {
    let outcomes = vec![("3-0".to_string(), true), ("3-1".to_string(), true)];
    assert_eq!(ids_to_ack(&outcomes), vec!["3-0", "3-1"]);
}

#[test]
fn result_variant_matches_bool_variant() {
    let outcomes: Vec<(String, Result<(), String>)> = vec![
        ("4-0".to_string(), Ok(())),
        ("4-1".to_string(), Err("db down".into())),
    ];
    assert_eq!(ids_to_ack_results(&outcomes), vec!["4-0"]);
}
