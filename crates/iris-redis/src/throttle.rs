//! Cluster-wide egress throttle backend wiring (spec 004 US2, SC-003).
//!
//! kumod enforces the actual rate limits and keeps the shared counters in
//! Redis/Valkey itself (via `kumo.configure_redis_throttles` in the generated
//! policy). iris's only job is to decide WHETHER distributed throttles engage and
//! to hand the policy the backend node seed — there is no per-record work for iris
//! here. This helper centralizes that decision so `main.rs` and the renderer agree.

/// Resolve whether cluster-wide throttles should engage and, if so, the Redis/
/// Valkey node seed the generated policy passes to `kumo.configure_redis_throttles`.
///
/// Engages only when the operator opted in (`requested`), clustering is on, and a
/// redis seed is available — otherwise returns `None` and the single-node default
/// (independent per-node limits) is unchanged.
#[must_use]
pub fn throttle_backend_node(
    requested: bool,
    cluster_enabled: bool,
    redis_seed: &str,
) -> Option<String> {
    if requested && cluster_enabled && !redis_seed.trim().is_empty() {
        Some(redis_seed.trim().to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::throttle_backend_node;

    #[test]
    fn engages_only_when_opted_in_clustered_and_seeded() {
        assert_eq!(
            throttle_backend_node(true, true, "redis://v:6379"),
            Some("redis://v:6379".to_string())
        );
        // Each precondition missing → no distributed throttles.
        assert_eq!(throttle_backend_node(false, true, "redis://v:6379"), None);
        assert_eq!(throttle_backend_node(true, false, "redis://v:6379"), None);
        assert_eq!(throttle_backend_node(true, true, "  "), None);
    }
}
