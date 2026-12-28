//! DKIM key generation (spec FR-028) and import. Produces a 2048-bit RSA keypair: the
//! private key as PKCS#8 PEM (to be encrypted at rest with [`crate::Cipher`])
//! and the public key as base64 DER for the published `v=DKIM1` TXT record.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::DomainError;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};

/// Receivers must not accept shorter ones (RFC 8301), and need not accept longer ones.
const MIN_BITS: usize = 1024;
const MAX_BITS: usize = 4096;
const MAX_PEM_BYTES: usize = 16 * 1024;

/// A DKIM keypair, generated or imported.
#[derive(Clone)]
pub struct GeneratedDkimKey {
    /// PKCS#8 PEM private key (encrypt before persisting).
    pub private_pem: String,
    /// base64-encoded DER `SubjectPublicKeyInfo` for the DNS TXT record.
    pub public_b64: String,
}

impl std::fmt::Debug for GeneratedDkimKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeneratedDkimKey")
            .field("public_b64", &self.public_b64)
            .finish_non_exhaustive()
    }
}

impl GeneratedDkimKey {
    /// The full `v=DKIM1; k=rsa; p=…` TXT record value.
    #[must_use]
    pub fn txt_record(&self) -> String {
        format!("v=DKIM1; k=rsa; p={}", self.public_b64)
    }
}

/// Generate a 2048-bit RSA DKIM keypair.
///
/// # Errors
/// Returns an internal error if key generation or encoding fails.
pub fn generate() -> Result<GeneratedDkimKey, DomainError> {
    let mut rng = rand::thread_rng();
    let private = RsaPrivateKey::new(&mut rng, 2048)
        .map_err(|e| DomainError::internal(format!("dkim keygen: {e}")))?;
    encode(&private)
}

fn encode(private: &RsaPrivateKey) -> Result<GeneratedDkimKey, DomainError> {
    let private_pem = private
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| DomainError::internal(format!("dkim pem: {e}")))?
        .to_string();
    let public_der = RsaPublicKey::from(private)
        .to_public_key_der()
        .map_err(|e| DomainError::internal(format!("dkim der: {e}")))?;
    Ok(GeneratedDkimKey {
        private_pem,
        public_b64: B64.encode(public_der.as_bytes()),
    })
}

/// Read a private key that was made elsewhere, for example by OpenDKIM or OpenSSL: RSA in
/// PEM form, PKCS#8 or PKCS#1. Errors never contain any of it.
///
/// # Errors
/// A validation error that says what is wrong with the key.
pub fn import(pem: &str) -> Result<GeneratedDkimKey, DomainError> {
    let invalid = |text: &str| Err(DomainError::validation(text));
    if pem.len() > MAX_PEM_BYTES {
        return invalid("the private key is too long");
    }
    // Copied from a file or a web page.
    let pem: String = pem
        .trim()
        .lines()
        .flat_map(|line| [line.trim(), "\n"])
        .collect();
    if pem.contains("ENCRYPTED") {
        return invalid(
            "the private key has a passphrase; remove it first, for example with \
             `openssl pkey -in key.pem -out plain.pem`",
        );
    }
    let parsed = if pem.starts_with("-----BEGIN RSA PRIVATE KEY-----") {
        RsaPrivateKey::from_pkcs1_pem(&pem).ok()
    } else if pem.starts_with("-----BEGIN PRIVATE KEY-----") {
        RsaPrivateKey::from_pkcs8_pem(&pem).ok()
    } else {
        return invalid(
            "this is not a private key in PEM form; it starts with \
             `-----BEGIN PRIVATE KEY-----` or `-----BEGIN RSA PRIVATE KEY-----`",
        );
    };
    let Some(private) = parsed.filter(|k| k.validate().is_ok()) else {
        return invalid("the private key is damaged, or not an RSA key; only RSA is supported");
    };
    let bits = private.n().bits();
    if !(MIN_BITS..=MAX_BITS).contains(&bits) {
        return Err(DomainError::validation(format!(
            "the key has {bits} bits; it must have {MIN_BITS} to {MAX_BITS}"
        )));
    }
    encode(&private)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs1::EncodeRsaPrivateKey;

    #[test]
    fn generate_produces_pem_and_txt_record() {
        let key = generate().expect("generate dkim key");
        assert!(
            key.private_pem.contains("PRIVATE KEY"),
            "pem: {}",
            key.private_pem
        );
        assert!(!key.public_b64.is_empty());
        let txt = key.txt_record();
        assert!(txt.contains("v=DKIM1"));
        assert!(txt.contains("k=rsa"));
        assert!(txt.contains("p="));
    }

    #[test]
    fn keys_from_elsewhere_give_the_same_public_key() {
        let made = generate().unwrap();
        assert_eq!(
            import(&made.private_pem).unwrap().public_b64,
            made.public_b64
        );

        // As older tools write it, and as it arrives from a web page.
        let key = RsaPrivateKey::from_pkcs8_pem(&made.private_pem).unwrap();
        let old = key.to_pkcs1_pem(LineEnding::CRLF).unwrap().to_string();
        let pasted = format!("\n  {}\n\n", old.replace("\r\n", " \r\n  "));
        let read = import(&pasted).unwrap();
        assert_eq!(read.public_b64, made.public_b64);
        assert_eq!(read.private_pem, made.private_pem, "stored in one form");
    }

    #[test]
    fn unusable_keys_are_refused_without_showing_them() {
        let good = generate().unwrap().private_pem;
        let short = RsaPrivateKey::new(&mut rand::thread_rng(), 512).unwrap();
        let short = short.to_pkcs8_pem(LineEnding::LF).unwrap().to_string();
        let public = import(&good).unwrap().public_b64;
        // RFC 8410, section 10.3.
        let ed25519 = "-----BEGIN PRIVATE KEY-----\n\
            MC4CAQAwBQYDK2VwBCIEINTuctv5E1hK1bbY8fdp+K06/nwoy/HU++CXqI9EdVhC\n\
            -----END PRIVATE KEY-----";
        for (key, reason) in [
            (String::new(), "PEM form"),
            (public, "PEM form"),
            (good.replace("PRIVATE", "ENCRYPTED PRIVATE"), "passphrase"),
            (good.replacen("MII", "MIJ", 1), "damaged"),
            (good[..good.len() / 2].to_string(), "damaged"),
            (ed25519.to_string(), "only RSA"),
            (short, "512 bits"),
            ("x".repeat(20_000), "too long"),
        ] {
            let e = import(&key).expect_err(reason);
            assert_eq!(e.kind(), iris_core::ErrorKind::Validation);
            assert!(e.message.contains(reason), "{reason}: {}", e.message);
        }
    }
}
