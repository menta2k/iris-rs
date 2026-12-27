//! Certificates, the ACME account and DNS providers (spec 010 D6).

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::DomainResult;

/// Longest stored error text.
pub const MAX_CERTIFICATE_ERROR_CHARS: usize = 500;

/// Where the chain and the key of a domain are on every node.
#[must_use]
pub fn certificate_paths(dir: &Path, domain: &str) -> (PathBuf, PathBuf) {
    let dir = dir.join(domain);
    (dir.join("fullchain.pem"), dir.join("key.pem"))
}

/// A certificate without its secret parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Certificate {
    pub id: Uuid,
    pub domain: String,
    /// `pending`, `active`, `failed`, `expired` or `simulated`.
    pub status: String,
    pub expires_at: Option<DateTime<Utc>>,
    /// Why the last attempt failed. Set on an active one if its renewal fails.
    pub last_error: Option<String>,
    pub attempts: i32,
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// SHA-256 of the certificate.
    pub fingerprint: Option<String>,
    pub dns_provider_id: Option<Uuid>,
}

/// An issued certificate, with its key encrypted.
#[derive(Clone)]
pub struct StoredCertificate {
    pub domain: String,
    /// The full chain.
    pub cert_pem: String,
    pub key_enc: String,
    pub fingerprint: String,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for StoredCertificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCertificate")
            .field("domain", &self.domain)
            .field("fingerprint", &self.fingerprint)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// The account at the certificate authority.
#[derive(Clone, PartialEq, Eq)]
pub struct AcmeAccount {
    pub email: String,
    pub directory_url: String,
    /// Set after the first registration.
    pub credentials_enc: Option<String>,
}

impl std::fmt::Debug for AcmeAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcmeAccount")
            .field("directory_url", &self.directory_url)
            .field("registered", &self.credentials_enc.is_some())
            .finish_non_exhaustive()
    }
}

/// A DNS provider without its secret settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DnsProviderRecord {
    pub id: Uuid,
    pub name: String,
    pub driver: String,
}

/// Which certificates need work.
#[derive(Debug, Clone, Copy)]
pub struct ClaimRule {
    /// Renew this long before the expiry.
    pub renew_before: Duration,
    /// Nobody else takes the certificate for this long, unless a result is
    /// recorded earlier.
    pub lease: Duration,
}

#[async_trait]
pub trait CertificateRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<Certificate>>;
    /// A new certificate to be issued. Conflict if the domain already has one.
    async fn request(
        &self,
        domain: &str,
        dns_provider_id: Option<Uuid>,
    ) -> DomainResult<Certificate>;
    /// Issue it again now. An active certificate stays active meanwhile.
    async fn renew(&self, id: Uuid) -> DomainResult<Certificate>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;

    /// Take one certificate that is waiting, due for a retry or close to expiry.
    async fn claim_due(&self, rule: ClaimRule) -> DomainResult<Option<Certificate>>;
    async fn record_issued(&self, id: Uuid, issued: &StoredCertificate) -> DomainResult<()>;
    async fn record_simulated(&self, id: Uuid, expires_at: DateTime<Utc>) -> DomainResult<()>;
    /// Keeps a current certificate in use (FR-013).
    async fn record_failure(
        &self,
        id: Uuid,
        error: &str,
        retry_at: DateTime<Utc>,
    ) -> DomainResult<()>;
    /// Mark active certificates whose time has passed. Returns how many.
    async fn expire(&self) -> DomainResult<u64>;
    /// Everything the nodes have to install.
    async fn active(&self) -> DomainResult<Vec<StoredCertificate>>;

    async fn account(&self) -> DomainResult<Option<AcmeAccount>>;
    /// Another directory needs a new registration, so the credentials are dropped.
    async fn save_account(&self, email: &str, directory_url: &str) -> DomainResult<AcmeAccount>;
    /// Ignored if the directory was changed meanwhile.
    async fn save_account_credentials(
        &self,
        directory_url: &str,
        credentials_enc: &str,
    ) -> DomainResult<()>;

    async fn dns_providers(&self) -> DomainResult<Vec<DnsProviderRecord>>;
    async fn create_dns_provider(
        &self,
        name: &str,
        driver: &str,
        config_enc: &str,
    ) -> DomainResult<DnsProviderRecord>;
    /// Conflict while a certificate uses it.
    async fn delete_dns_provider(&self, id: Uuid) -> DomainResult<()>;
    async fn dns_provider_config(&self, id: Uuid) -> DomainResult<String>;
}
