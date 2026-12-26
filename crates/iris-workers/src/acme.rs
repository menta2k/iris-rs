//! The `acme-renewer` worker (US7): issue/renew certificates for records that
//! are expiring and persist the result (encrypted key). The renewal step is
//! factored into [`AcmeRenewer`] for testing with a stub cert manager.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use iris_acme::CertificateManager;
use iris_core::{AcmeRepository, DomainResult};

use crate::{Worker, WorkerContext};

/// Renews certificates expiring within the configured window.
pub struct AcmeRenewer {
    repo: Arc<dyn AcmeRepository>,
    manager: Arc<dyn CertificateManager>,
    renew_before_days: i64,
}

impl std::fmt::Debug for AcmeRenewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcmeRenewer").finish_non_exhaustive()
    }
}

impl AcmeRenewer {
    #[must_use]
    pub fn new(
        repo: Arc<dyn AcmeRepository>,
        manager: Arc<dyn CertificateManager>,
        renew_before_days: i64,
    ) -> Self {
        Self {
            repo,
            manager,
            renew_before_days,
        }
    }

    /// Issue the initial cert for a domain + record it active.
    ///
    /// # Errors
    /// Propagates issuance + persistence errors.
    pub async fn issue(&self, domain: &str) -> DomainResult<()> {
        let issued = self.manager.issue(domain).await?;
        self.repo
            .record_issued(&issued.domain, issued.expires_at)
            .await
    }

    /// Renew every certificate expiring before the window. Returns the count.
    ///
    /// # Errors
    /// Propagates repository errors; per-cert issuance errors abort that cert
    /// only via the returned error on the first failure.
    pub async fn renew_due(&self) -> DomainResult<usize> {
        let cutoff = Utc::now() + ChronoDuration::days(self.renew_before_days);
        let due = self.repo.expiring_before(cutoff).await?;
        let mut renewed = 0;
        for cert in due {
            let issued = self.manager.issue(&cert.domain).await?;
            self.repo
                .record_issued(&issued.domain, issued.expires_at)
                .await?;
            renewed += 1;
        }
        Ok(renewed)
    }
}

/// Supervised worker that renews due certificates on a daily-ish cadence.
pub struct AcmeRenewerWorker {
    renewer: AcmeRenewer,
    cadence: Duration,
}

impl std::fmt::Debug for AcmeRenewerWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcmeRenewerWorker").finish_non_exhaustive()
    }
}

impl AcmeRenewerWorker {
    #[must_use]
    pub fn new(renewer: AcmeRenewer, cadence: Duration) -> Self {
        Self { renewer, cadence }
    }
}

#[async_trait]
impl Worker for AcmeRenewerWorker {
    fn name(&self) -> String {
        "acme-renewer".to_string()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            match self.renewer.renew_due().await {
                Ok(n) if n > 0 => tracing::info!("renewed {n} certificate(s)"),
                Ok(_) => {}
                Err(e) => tracing::warn!("acme renewal failed: {e}"),
            }
            tokio::time::sleep(self.cadence).await;
        }
    }
}
