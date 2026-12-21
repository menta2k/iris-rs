//! Ack-gating (research D2): when consuming a stream, XACK **only** the entries
//! whose downstream (Postgres) write succeeded. Entries whose write failed — e.g.
//! because Postgres is unreachable — stay in the consumer-group Pending Entries
//! List and are redelivered later, so the clustered Valkey is the durable buffer
//! and recovery replays them (idempotently, via upsert) with no loss.
//!
//! This module is the pure gating rule, unit-testable without Redis. The async
//! worker wiring (read → persist each → ack the survivors) is built on it in the
//! ingest workers (task T026).

/// From per-entry outcomes `(entry_id, persisted_ok)`, return the ids to XACK —
/// exactly the ones that persisted. A failed entry is deliberately omitted so it
/// remains pending (buffered) for redelivery.
#[must_use]
pub fn ids_to_ack(outcomes: &[(String, bool)]) -> Vec<String> {
    outcomes
        .iter()
        .filter(|(_, ok)| *ok)
        .map(|(id, _)| id.clone())
        .collect()
}

/// Convenience over `Result` outcomes: an `Ok` entry is acked, an `Err` entry is
/// left pending.
#[must_use]
pub fn ids_to_ack_results<E>(outcomes: &[(String, Result<(), E>)]) -> Vec<String> {
    outcomes
        .iter()
        .filter(|(_, r)| r.is_ok())
        .map(|(id, _)| id.clone())
        .collect()
}
