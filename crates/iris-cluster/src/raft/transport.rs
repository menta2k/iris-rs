//! Secure inter-node channel (task T011; research D7, Constitution VIII).
//!
//! Every Raft RPC between nodes is authenticated with an **HMAC-SHA256 over the
//! request body**, keyed by the shared `cluster.secret`. The secret itself never
//! crosses the wire — only a per-message tag derived from it — so an
//! unauthenticated peer cannot forge or replay-mutate an append-entries/vote RPC.
//!
//! ## Why shared-secret HMAC (not mTLS)
//!
//! mTLS was considered (research D7 lists it first). It gives the strongest
//! identity guarantee but needs per-node certificate provisioning, rotation and a
//! CA — heavy operational weight for a 3-node cluster and more than the single
//! shared `cluster.secret` the config already carries. HMAC authentication over
//! the existing axum/reqwest stack reuses that one secret, adds no new moving
//! parts, and gives message authentication + integrity. **Confidentiality** is
//! obtained by pointing peers at `https://` URLs (reqwest here is built with
//! rustls-tls), i.e. HMAC-auth *over* TLS — the D7 fallback, chosen as primary.
//! Swapping in mTLS later is contained to this module + the network factory.

use hmac::{Hmac, Mac};
use sha2::Sha256;

use iris_core::DomainError;

/// HTTP header carrying the hex-encoded HMAC tag of the request body.
pub const AUTH_HEADER: &str = "x-iris-cluster-auth";

type HmacSha256 = Hmac<Sha256>;

/// Authenticates Raft RPC bodies with the shared cluster secret.
#[derive(Clone)]
pub struct Signer {
    key: Vec<u8>,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never log the key material.
        f.write_str("Signer(<redacted>)")
    }
}

impl Signer {
    /// Build a signer from the shared cluster secret.
    ///
    /// # Errors
    /// Returns a validation error if the secret is empty.
    pub fn new(secret: &str) -> Result<Self, DomainError> {
        if secret.trim().is_empty() {
            return Err(DomainError::validation(
                "cluster.secret must be non-empty for the inter-node channel",
            ));
        }
        Ok(Self {
            key: secret.as_bytes().to_vec(),
        })
    }

    /// Compute the hex HMAC-SHA256 tag for `body`.
    #[must_use]
    pub fn sign(&self, body: &[u8]) -> String {
        // `new_from_slice` accepts keys of any length and never errors for HMAC.
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(body);
        hex::encode(mac.finalize().into_bytes())
    }

    /// Constant-time verify that `tag_hex` is the valid tag for `body`.
    #[must_use]
    pub fn verify(&self, body: &[u8], tag_hex: &str) -> bool {
        let Ok(tag) = hex::decode(tag_hex) else {
            return false;
        };
        let mut mac =
            <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(body);
        mac.verify_slice(&tag).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let s = Signer::new("top-secret").unwrap();
        let body = b"append-entries-payload";
        let tag = s.sign(body);
        assert!(s.verify(body, &tag));
        assert!(!s.verify(b"tampered", &tag));
        // Wrong key fails.
        let other = Signer::new("different").unwrap();
        assert!(!other.verify(body, &tag));
    }

    #[test]
    fn empty_secret_rejected() {
        assert!(Signer::new("  ").is_err());
    }
}
