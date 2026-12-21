//! SHA-256 helpers + init-block extraction for the reload-vs-restart decision.

use sha2::{Digest, Sha256};

const INIT_BEGIN: &str = "--#iris:init-begin";
const INIT_END: &str = "--#iris:init-end";

/// Hex-encoded SHA-256 of `s`.
#[must_use]
pub fn sha256_hex(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Extract the text of the `init` block (between the markers, inclusive). If the
/// markers are absent, returns the whole content (conservative: any change forces
/// a restart).
#[must_use]
pub fn init_block(content: &str) -> &str {
    match (content.find(INIT_BEGIN), content.find(INIT_END)) {
        (Some(start), Some(end)) if end >= start => {
            let end = end + INIT_END.len();
            &content[start..end]
        }
        _ => content,
    }
}

/// `(full_checksum, init_checksum)` for a rendered policy.
#[must_use]
pub fn checksums(content: &str) -> (String, String) {
    (sha256_hex(content), sha256_hex(init_block(content)))
}
