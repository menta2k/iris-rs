//! DKIM key generation (spec FR-028). Produces a 2048-bit RSA keypair: the
//! private key as PKCS#8 PEM (to be encrypted at rest with [`crate::Cipher`])
//! and the public key as base64 DER for the published `v=DKIM1` TXT record.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::DomainError;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::{RsaPrivateKey, RsaPublicKey};

/// A freshly generated DKIM keypair.
#[derive(Debug, Clone)]
pub struct GeneratedDkimKey {
    /// PKCS#8 PEM private key (encrypt before persisting).
    pub private_pem: String,
    /// base64-encoded DER `SubjectPublicKeyInfo` for the DNS TXT record.
    pub public_b64: String,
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
    let public = RsaPublicKey::from(&private);

    let private_pem = private
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|e| DomainError::internal(format!("dkim pem: {e}")))?
        .to_string();
    let public_der = public
        .to_public_key_der()
        .map_err(|e| DomainError::internal(format!("dkim der: {e}")))?;
    let public_b64 = B64.encode(public_der.as_bytes());

    Ok(GeneratedDkimKey {
        private_pem,
        public_b64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
