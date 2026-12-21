//! Lua lint gate (spec Principle V, FR-018): parse the rendered policy with
//! `full_moon`; any parse error means the policy is invalid and MUST NOT be
//! applied. Pure static analysis — no Lua runtime, no side effects.

/// Parse `lua` and return a list of human-readable issues. Empty means valid.
#[must_use]
pub fn lint(lua: &str) -> Vec<String> {
    match full_moon::parse(lua) {
        Ok(_) => Vec::new(),
        Err(errors) => errors.into_iter().map(|e| e.to_string()).collect(),
    }
}
