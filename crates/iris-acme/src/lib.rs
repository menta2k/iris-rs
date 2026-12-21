//! `iris-acme` — certificate issuance/renewal (US7). A [`CertificateManager`]
//! abstracts the ACME flow so the control plane runs with no live CA: the
//! [`StubCertManager`] mints a self-signed certificate via rcgen so TLS
//! Certificates + the acme-renewer worker are exercisable end-to-end offline.
//!
//! NOTE (spec Assumptions): the live DNS-01 / HTTP-01 flow (instant-acme)
//! must be validated against Let's Encrypt staging before production use.

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iris_core::{DomainError, DomainResult};

/// A freshly issued certificate + its validity window.
#[derive(Debug, Clone)]
pub struct IssuedCertificate {
    pub domain: String,
    pub cert_pem: String,
    pub key_pem: String,
    pub expires_at: DateTime<Utc>,
}

/// Issues + renews certificates for a domain.
#[async_trait]
pub trait CertificateManager: Send + Sync {
    /// Issue (or renew) a certificate for `domain`.
    async fn issue(&self, domain: &str) -> DomainResult<IssuedCertificate>;
}

/// Offline manager: self-signed certs with a fixed validity (stub mode).
#[derive(Debug, Clone)]
pub struct StubCertManager {
    validity_days: i64,
}

impl Default for StubCertManager {
    fn default() -> Self {
        Self { validity_days: 90 }
    }
}

impl StubCertManager {
    #[must_use]
    pub fn new(validity_days: i64) -> Self {
        Self { validity_days }
    }
}

#[async_trait]
impl CertificateManager for StubCertManager {
    async fn issue(&self, domain: &str) -> DomainResult<IssuedCertificate> {
        if domain.is_empty() {
            return Err(DomainError::validation("domain required"));
        }
        let cert = rcgen::generate_simple_self_signed(vec![domain.to_string()])
            .map_err(|e| DomainError::internal(format!("cert generation failed: {e}")))?;
        Ok(IssuedCertificate {
            domain: domain.to_string(),
            cert_pem: cert.cert.pem(),
            key_pem: cert.key_pair.serialize_pem(),
            expires_at: Utc::now() + Duration::days(self.validity_days),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stub_issues_self_signed_cert() {
        let m = StubCertManager::default();
        let issued = m.issue("mail.example.com").await.unwrap();
        assert!(issued.cert_pem.contains("BEGIN CERTIFICATE"));
        assert!(issued.key_pem.contains("PRIVATE KEY"));
        assert!(issued.expires_at > Utc::now());
    }

    #[tokio::test]
    async fn empty_domain_rejected() {
        assert!(StubCertManager::default().issue("").await.is_err());
    }
}
