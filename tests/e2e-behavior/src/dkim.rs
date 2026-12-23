//! DKIM helpers for the sign/verify scenario (spec 005 FR-009). The pure, unit-tested core
//! is the `DKIM-Signature` tag parser and the simple-canonicalization body hash (`bh=`),
//! which prove a message carries a well-formed signature with a matching body hash without
//! needing the private key. Full `b=` RSA verification against the DNS-published selector key
//! is exercised by the live scenario (publishes the selector to the `dns` service).

use base64::Engine;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// A parsed `DKIM-Signature` header: each `tag=value` pair, whitespace folded out of values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DkimSignature(pub BTreeMap<String, String>);

impl DkimSignature {
    pub fn get(&self, tag: &str) -> Option<&str> {
        self.0.get(tag).map(|s| s.as_str())
    }

    pub fn selector(&self) -> Option<&str> {
        self.get("s")
    }

    pub fn domain(&self) -> Option<&str> {
        self.get("d")
    }

    pub fn algorithm(&self) -> Option<&str> {
        self.get("a")
    }

    pub fn body_hash(&self) -> Option<&str> {
        self.get("bh")
    }
}

/// Parse the value of a `DKIM-Signature` header (everything after the `:`).
/// Folding whitespace inside base64 values (`b=`, `bh=`) is stripped.
pub fn parse_dkim_signature(header_value: &str) -> DkimSignature {
    let mut map = BTreeMap::new();
    for part in header_value.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((k, v)) = part.split_once('=') {
            let key = k.trim().to_string();
            // Fold out all internal whitespace (headers wrap base64 across lines).
            let val: String = v.chars().filter(|c| !c.is_whitespace()).collect();
            map.insert(key, val);
        }
    }
    DkimSignature(map)
}

/// Compute the DKIM `bh=` value for the "simple" body canonicalization:
/// strip trailing empty lines, ensure a single terminating CRLF, SHA-256, base64.
pub fn body_hash_simple(body: &[u8]) -> String {
    let canon = canon_simple_body(body);
    let mut h = Sha256::new();
    h.update(&canon);
    base64::engine::general_purpose::STANDARD.encode(h.finalize())
}

/// Verify a message body against a signature's `bh=` tag (simple canonicalization).
pub fn verify_body_hash_simple(sig: &DkimSignature, body: &[u8]) -> bool {
    match sig.body_hash() {
        Some(bh) => bh == body_hash_simple(body),
        None => false,
    }
}

/// Simple body canonicalization (RFC 6376 §3.4.3): normalize to CRLF, remove all trailing
/// empty lines, then append exactly one CRLF. An empty body canonicalizes to a single CRLF.
fn canon_simple_body(body: &[u8]) -> Vec<u8> {
    let normalized = normalize_crlf(body);
    let mut end = normalized.len();
    while end >= 2 && &normalized[end - 2..end] == b"\r\n" {
        end -= 2;
    }
    let mut out = normalized[..end].to_vec();
    out.extend_from_slice(b"\r\n");
    out
}

/// Normalize lone LF and CRLF line endings to canonical CRLF.
fn normalize_crlf(body: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(body);
    let unix = s.replace("\r\n", "\n");
    unix.replace('\n', "\r\n").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tags_and_folds_base64() {
        let header = "v=1; a=rsa-sha256; d=example.com; s=sel1;\r\n\
            bh=AbCdEf==; b=Qm9k\r\n eVNpZ24=";
        let sig = parse_dkim_signature(header);
        assert_eq!(sig.algorithm(), Some("rsa-sha256"));
        assert_eq!(sig.domain(), Some("example.com"));
        assert_eq!(sig.selector(), Some("sel1"));
        assert_eq!(sig.body_hash(), Some("AbCdEf=="));
        // Folded whitespace inside b= is removed.
        assert_eq!(sig.get("b"), Some("Qm9keVNpZ24="));
    }

    #[test]
    fn empty_body_hash_is_canonical_crlf() {
        // Well-known DKIM empty-body (simple) hash.
        assert_eq!(
            body_hash_simple(b""),
            "frcCV1k9oG9oKj3dpUqdJg1PxRT2RSN/XKdLCPjaYaY="
        );
    }

    #[test]
    fn trailing_empty_lines_are_stripped() {
        // "test\r\n\r\n\r\n" canonicalizes to "test\r\n".
        let a = body_hash_simple(b"test\r\n\r\n\r\n");
        let b = body_hash_simple(b"test\r\n");
        let c = body_hash_simple(b"test");
        assert_eq!(a, b);
        assert_eq!(b, c);
    }

    #[test]
    fn lf_normalized_to_crlf() {
        assert_eq!(body_hash_simple(b"line\n"), body_hash_simple(b"line\r\n"));
    }

    #[test]
    fn body_hash_mismatch_fails_verification() {
        let good = body_hash_simple(b"the real body\r\n");
        let sig = parse_dkim_signature(&format!("v=1; bh={good}; b=xxxx"));
        assert!(verify_body_hash_simple(&sig, b"the real body\r\n"));
        assert!(!verify_body_hash_simple(&sig, b"a different body\r\n"));
    }
}
