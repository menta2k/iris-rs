//! Egress-source pinning (spec 004 US2, SC-004).
//!
//! When an egress pool has several sources (sending IPs), kumod re-picks a source
//! on every delivery attempt by default, so a message that retries can hop IPs and
//! blur its reputation. Pinning selects ONE source per message by a stable weighted
//! hash of the kumo message id, so every attempt for that message uses the same IP.
//!
//! The selection is a pure function of the message id and the pool's weighted
//! sources, so the generated Lua policy (which re-implements the same FNV-1a hash
//! and cumulative-weight walk at runtime) and this reference agree, and the choice
//! is deterministic across retries.

/// 64-bit FNV-1a over the bytes of `s`. Chosen because it is trivial to reproduce
/// identically in the generated Lua, needs no external hash, and spreads message
/// ids evenly enough for weighted source selection.
#[must_use]
pub fn fnv1a_64(s: &str) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

/// Pick the pinned source for `msg_id` from `sources` (name, weight), by a stable
/// weighted hash. Returns `None` when there are no positively-weighted sources, and
/// the sole source when there is exactly one (pinning is a no-op for single/unknown
/// pools — SC-004). Sources are considered in the given order; the caller keeps that
/// order stable (e.g. sorted by name) so the choice does not drift between renders.
#[must_use]
pub fn pin_egress_source<'a>(msg_id: &str, sources: &'a [(String, u32)]) -> Option<&'a str> {
    // Only positively-weighted sources participate.
    let weighted: Vec<&'a (String, u32)> = sources.iter().filter(|(_, w)| *w > 0).collect();
    match weighted.as_slice() {
        [] => None,
        [only] => Some(only.0.as_str()),
        _ => {
            let total: u64 = weighted.iter().map(|(_, w)| u64::from(*w)).sum();
            // total >= 2 here (≥2 sources, each weight ≥1), so the modulo is defined.
            let mut target = fnv1a_64(msg_id) % total;
            for (name, w) in &weighted {
                let w = u64::from(*w);
                if target < w {
                    return Some(name.as_str());
                }
                target -= w;
            }
            // Unreachable (target < total), but fall back to the last source.
            weighted.last().map(|(n, _)| n.as_str())
        }
    }
}
