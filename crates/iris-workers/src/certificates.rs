//! Obtains and renews certificates (spec 010 US3). One node does it; the result is
//! stored encrypted, and `cert_files` puts it on every node.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_acme::{CertificateAuthority, DnsProvider, UNKNOWN_ACCOUNT};
use iris_core::{
    AcmeAccount, Certificate, CertificateRepository, ClaimRule, DomainError, DomainResult,
    StoredCertificate,
};
use iris_secrets::Cipher;

use crate::leader_only::Job;

const INTERVAL: Duration = Duration::from_secs(20);
const RULE: ClaimRule = ClaimRule {
    renew_before: Duration::from_secs(30 * 86_400),
    lease: Duration::from_secs(20 * 60),
};
/// Less than the lease, so that two nodes never order the same certificate.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Pauses after the first, second and every later failure. Authorities limit how
/// often one may fail.
const RETRY_HOURS: [i64; 3] = [1, 6, 24];
const SIMULATED_DAYS: i64 = 90;

/// Connects to a DNS provider with its decrypted settings.
pub type DnsProviders =
    Arc<dyn Fn(&str) -> DomainResult<Box<dyn DnsProvider>> + Send + Sync + 'static>;

/// Issues what is waiting or close to expiry.
pub struct CertificateJob {
    repo: Arc<dyn CertificateRepository>,
    authority: Arc<dyn CertificateAuthority>,
    dns: DnsProviders,
    cipher: Cipher,
    simulated: bool,
}

impl std::fmt::Debug for CertificateJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertificateJob").finish_non_exhaustive()
    }
}

impl CertificateJob {
    #[must_use]
    pub fn new(
        repo: Arc<dyn CertificateRepository>,
        authority: Arc<dyn CertificateAuthority>,
        dns: DnsProviders,
        cipher: Cipher,
        simulated: bool,
    ) -> Self {
        Self {
            repo,
            authority,
            dns,
            cipher,
            simulated,
        }
    }

    async fn process(&self, certificate: &Certificate) -> DomainResult<()> {
        let domain = &certificate.domain;
        if self.simulated {
            let expires = Utc::now() + chrono::Duration::days(SIMULATED_DAYS);
            return self.repo.record_simulated(certificate.id, expires).await;
        }
        let issued = tokio::time::timeout(ATTEMPT_TIMEOUT, self.issue(certificate))
            .await
            .unwrap_or_else(|_| Err(DomainError::upstream("the attempt took too long")));
        match issued {
            Ok(issued) => {
                tracing::info!(domain, expires_at = %issued.expires_at, "certificate issued");
                self.repo.record_issued(certificate.id, &issued).await
            }
            Err(e) => {
                let attempt = usize::try_from(certificate.attempts).unwrap_or_default();
                let hours = RETRY_HOURS[attempt.min(RETRY_HOURS.len() - 1)];
                tracing::warn!(
                    domain,
                    "no certificate, next try in {hours} h: {}",
                    e.message
                );
                let retry_at = Utc::now() + chrono::Duration::hours(hours);
                self.repo
                    .record_failure(certificate.id, &e.message, retry_at)
                    .await
            }
        }
    }

    async fn issue(&self, certificate: &Certificate) -> DomainResult<StoredCertificate> {
        let provider = certificate.dns_provider_id.ok_or_else(|| {
            DomainError::validation(
                "no DNS provider is set; delete the certificate and request it again",
            )
        })?;
        let settings = self.repo.dns_provider_config(provider).await?;
        let dns = (self.dns)(&self.cipher.decrypt_str(&settings)?)?;
        let account = self.repo.account().await?.ok_or_else(|| {
            DomainError::validation("there is no account at a certificate authority")
        })?;
        let credentials = self.credentials(&account).await?;
        let domain = &certificate.domain;
        let mut issued = self
            .authority
            .issue(&credentials, domain, dns.as_ref())
            .await;
        if matches!(&issued, Err(e) if e.message.contains(UNKNOWN_ACCOUNT)) {
            tracing::warn!("the certificate authority does not know the account, opening it again");
            let credentials = self.open_account(&account).await?;
            issued = self
                .authority
                .issue(&credentials, domain, dns.as_ref())
                .await;
        }
        let issued = issued?;
        Ok(StoredCertificate {
            domain: certificate.domain.clone(),
            key_enc: self.cipher.encrypt_str(&issued.key_pem)?,
            cert_pem: issued.cert_pem,
            fingerprint: issued.fingerprint,
            expires_at: issued.expires_at,
        })
    }

    /// Those of the account, which is opened at first use.
    async fn credentials(&self, account: &AcmeAccount) -> DomainResult<String> {
        if let Some(encrypted) = &account.credentials_enc {
            return self.cipher.decrypt_str(encrypted);
        }
        self.open_account(account).await
    }

    async fn open_account(&self, account: &AcmeAccount) -> DomainResult<String> {
        let credentials = self
            .authority
            .register(&account.email, &account.directory_url)
            .await?;
        self.repo
            .save_account_credentials(
                &account.directory_url,
                &self.cipher.encrypt_str(&credentials)?,
            )
            .await?;
        Ok(credentials)
    }
}

#[async_trait]
impl Job for CertificateJob {
    fn name(&self) -> String {
        "certificates".into()
    }

    fn interval(&self) -> Duration {
        INTERVAL
    }

    async fn tick(&self) -> DomainResult<()> {
        self.repo.expire().await?;
        // Until there is an account, requests wait instead of failing.
        if !self.simulated && self.repo.account().await?.is_none() {
            return Ok(());
        }
        while let Some(certificate) = self.repo.claim_due(RULE).await? {
            self.process(&certificate).await?;
        }
        Ok(())
    }
}
