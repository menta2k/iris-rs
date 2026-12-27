//! Reads what Iris needs to know from a certificate.

use chrono::{DateTime, Utc};
use iris_core::{DomainError, DomainResult};
use sha2::{Digest, Sha256};

/// About the first certificate of a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateInfo {
    /// SHA-256 of the certificate in lower-case hex, like `openssl x509 -fingerprint`.
    pub fingerprint: String,
    pub expires_at: DateTime<Utc>,
}

/// # Errors
/// If `pem` does not start with a certificate.
pub fn describe(pem: &str) -> DomainResult<CertificateInfo> {
    let invalid = |e: String| DomainError::upstream(format!("unreadable certificate: {e}"));
    let (_, block) =
        x509_parser::pem::parse_x509_pem(pem.as_bytes()).map_err(|e| invalid(e.to_string()))?;
    let certificate = block.parse_x509().map_err(|e| invalid(e.to_string()))?;
    let expires = certificate.validity().not_after.timestamp();
    Ok(CertificateInfo {
        fingerprint: hex::encode(Sha256::digest(&block.contents)),
        expires_at: DateTime::from_timestamp(expires, 0)
            .ok_or_else(|| invalid("impossible expiry".into()))?,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_is_not_a_certificate() {
        assert!(super::describe("hello").is_err());
    }
}
