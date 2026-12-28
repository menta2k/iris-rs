//! Making and recognising API keys (spec 025).

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};

/// Tells a key from a session, and lets secret scanners find it.
const PREFIX: &str = "iris_";
const HINT_CHARS: usize = 9;

/// A new key. `plain` is for its user only and is not kept.
pub struct GeneratedKey {
    pub plain: String,
    pub hint: String,
    pub hash: Vec<u8>,
}

/// Without `plain`, which must not get into logs.
impl std::fmt::Debug for GeneratedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeneratedKey")
            .field("hint", &self.hint)
            .finish_non_exhaustive()
    }
}

#[must_use]
pub fn generate_api_key() -> GeneratedKey {
    let mut secret = [0u8; 32];
    OsRng.fill_bytes(&mut secret);
    let plain = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(secret));
    GeneratedKey {
        hint: plain[..HINT_CHARS].to_string(),
        hash: hash_api_key(&plain),
        plain,
    }
}

#[must_use]
pub fn is_api_key(token: &str) -> bool {
    token.starts_with(PREFIX)
}

/// A key is 256 random bits: nobody can guess it, so a fast hash without salt is enough.
#[must_use]
pub fn hash_api_key(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_long_different_and_recognised() {
        let (a, b) = (generate_api_key(), generate_api_key());
        assert_ne!(a.plain, b.plain);
        assert_eq!(a.plain.len(), 48);
        assert!(is_api_key(&a.plain) && !is_api_key("eyJhbGciOi"));
        assert!(a.plain.starts_with(&a.hint));
        assert_eq!(a.hash, hash_api_key(&a.plain));
        assert_ne!(a.hash, b.hash);
        assert!(!format!("{a:?}").contains(&a.plain));
    }
}
