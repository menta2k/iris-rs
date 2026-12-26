//! SHA-256 helpers + init-block extraction for the reload-vs-restart decision.

use iris_core::ConfigSnapshot;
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

/// Checksum identifying a **published** cluster snapshot. Nodes re-adopt within an
/// epoch only when this changes, and per-node scope (`Listener.node_id`,
/// `Vmta.owner_node`) never appears in the shared render, so it is mixed in here;
/// otherwise a scope-only edit would be published but never adopted.
#[must_use]
pub fn publish_checksum(snapshot: &ConfigSnapshot, rendered_checksum: &str) -> String {
    let mut scopes: Vec<String> = snapshot
        .listeners
        .iter()
        .map(|l| format!("listener {:?} {:?}", l.name, l.node_id))
        .chain(
            snapshot
                .vmtas
                .iter()
                .map(|v| format!("vmta {:?} {:?}", v.name, v.owner_node)),
        )
        .collect();
    scopes.sort();
    sha256_hex(&format!("{rendered_checksum}\n{}", scopes.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iris_core::entity::Vmta;

    fn snapshot(owner: Option<&str>) -> ConfigSnapshot {
        ConfigSnapshot {
            vmtas: vec![Vmta {
                id: uuid::Uuid::nil(),
                name: "v".into(),
                ip_address: "203.0.113.5".into(),
                ehlo_domain: "v.example.com".into(),
                tls_mode: "opportunistic".into(),
                egress_identity: None,
                proxy_server: None,
                owner_node: owner.map(str::to_string),
                enabled: true,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn scope_only_change_alters_the_published_checksum() {
        let (none, one, two) = (
            snapshot(None),
            snapshot(Some("iris-1")),
            snapshot(Some("iris-2")),
        );
        // The shared render cannot tell these apart — the published checksum must.
        let rendered = crate::render(&none).unwrap().checksum;
        assert_eq!(rendered, crate::render(&one).unwrap().checksum);
        assert_ne!(
            publish_checksum(&none, &rendered),
            publish_checksum(&one, &rendered)
        );
        assert_ne!(
            publish_checksum(&one, &rendered),
            publish_checksum(&two, &rendered)
        );
        assert_eq!(
            publish_checksum(&one, &rendered),
            publish_checksum(&one, &rendered)
        );
    }
}
