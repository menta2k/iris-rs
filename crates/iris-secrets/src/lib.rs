//! `iris-secrets` — AES-256-GCM encryption for secrets stored at rest (mailbox
//! and injection passwords, ACME keys, external API keys). Fail-closed: without a
//! valid key the cipher cannot be constructed, so callers cannot accidentally
//! store plaintext (spec FR-046, SC-007).
//!
//! Token format: base64( 12-byte nonce || ciphertext||tag ). A fresh random
//! nonce is used for every encryption. Plaintext is never logged.

use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{AeadCore, Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::DomainError;

pub mod dkim;
pub mod materialize;
pub use dkim::{generate as generate_dkim_key, import as import_dkim_key, GeneratedDkimKey};
pub use materialize::{write_env_file, write_key_file};

const NONCE_LEN: usize = 12; // 96-bit GCM nonce
const KEY_LEN: usize = 32; // 256-bit key

/// An AES-256-GCM cipher bound to a single key.
#[derive(Clone)]
pub struct Cipher {
    inner: Aes256Gcm,
}

// Avoid leaking key material via Debug.
impl std::fmt::Debug for Cipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cipher").finish_non_exhaustive()
    }
}

impl Cipher {
    /// Build from raw 32 bytes.
    ///
    /// # Errors
    /// Returns a validation error if `key` is not exactly 32 bytes.
    pub fn from_bytes(key: &[u8]) -> Result<Self, DomainError> {
        if key.len() != KEY_LEN {
            return Err(DomainError::validation(format!(
                "encryption key must be {KEY_LEN} bytes, got {}",
                key.len()
            )));
        }
        let key = Key::<Aes256Gcm>::from_slice(key);
        Ok(Self {
            inner: Aes256Gcm::new(key),
        })
    }

    /// Build from a 64-char hex string (32 bytes).
    ///
    /// # Errors
    /// Returns a validation error if `hex` is not 64 valid hex chars.
    pub fn from_hex_key(hex: &str) -> Result<Self, DomainError> {
        let hex = hex.trim();
        if hex.len() != KEY_LEN * 2 {
            return Err(DomainError::validation(
                "encryption key must be 64 hex characters (32 bytes)",
            ));
        }
        let hb = hex.as_bytes();
        let mut bytes = [0u8; KEY_LEN];
        for (i, b) in bytes.iter_mut().enumerate() {
            let hi = (hb[2 * i] as char).to_digit(16);
            let lo = (hb[2 * i + 1] as char).to_digit(16);
            match (hi, lo) {
                (Some(h), Some(l)) => *b = (h * 16 + l) as u8,
                _ => return Err(DomainError::validation("invalid hex in encryption key")),
            }
        }
        Self::from_bytes(&bytes)
    }

    /// Build from an environment variable holding the hex key. Fail-closed: a
    /// missing or empty variable is an error, never a silent no-op.
    ///
    /// # Errors
    /// Returns a validation error when the variable is absent, empty, or invalid.
    pub fn from_env(var: &str) -> Result<Self, DomainError> {
        let raw = std::env::var(var).map_err(|_| {
            DomainError::validation(format!("{var} is required to store secrets but is not set"))
        })?;
        if raw.trim().is_empty() {
            return Err(DomainError::validation(format!("{var} is set but empty")));
        }
        Self::from_hex_key(&raw)
    }

    /// Encrypt `plaintext`, returning a self-describing base64 token.
    ///
    /// # Errors
    /// Returns an internal error if the AEAD operation fails (should not happen
    /// for valid inputs).
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<String, DomainError> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .inner
            .encrypt(&nonce, plaintext)
            .map_err(|_| DomainError::internal("encryption failed"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ciphertext);
        Ok(B64.encode(out))
    }

    /// Convenience: encrypt a UTF-8 string.
    ///
    /// # Errors
    /// See [`Cipher::encrypt`].
    pub fn encrypt_str(&self, plaintext: &str) -> Result<String, DomainError> {
        self.encrypt(plaintext.as_bytes())
    }

    /// Decrypt a token produced by [`Cipher::encrypt`].
    ///
    /// # Errors
    /// Returns a validation error for a malformed token, or an internal error if
    /// authentication fails (wrong key or tampered ciphertext).
    pub fn decrypt(&self, token: &str) -> Result<Vec<u8>, DomainError> {
        let raw = B64
            .decode(token.trim())
            .map_err(|_| DomainError::validation("invalid secret token encoding"))?;
        if raw.len() <= NONCE_LEN {
            return Err(DomainError::validation("secret token too short"));
        }
        let (nonce_bytes, ciphertext) = raw.split_at(NONCE_LEN);
        let nonce = Nonce::from_slice(nonce_bytes);
        self.inner.decrypt(nonce, ciphertext).map_err(|_| {
            DomainError::internal("secret decryption failed (bad key or tampered data)")
        })
    }

    /// Convenience: decrypt to a UTF-8 string.
    ///
    /// # Errors
    /// See [`Cipher::decrypt`]; also errors if the plaintext is not valid UTF-8.
    pub fn decrypt_str(&self, token: &str) -> Result<String, DomainError> {
        let bytes = self.decrypt(token)?;
        String::from_utf8(bytes).map_err(|_| DomainError::internal("decrypted secret is not UTF-8"))
    }
}
