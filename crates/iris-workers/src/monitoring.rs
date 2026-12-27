//! The `monitoring` worker (US6): for each pending probe, fetch its mailbox,
//! determine inbox-vs-spam placement, persist it, and record lifecycle events.
//! Fetching is behind the [`MailboxFetcher`] trait + credentials are decrypted
//! only in memory (spec FR-034, FR-046). The reconcile step is factored into
//! [`MonitoringReconciler`] for testing with a fake fetcher + repo.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainResult, MonitoringRepository};
use iris_monitoring::{MailboxCredentials, MailboxFetcher};
use iris_secrets::Cipher;
use serde_json::json;

use crate::{Worker, WorkerContext};

/// Decrypts credentials + resolves placement for pending probes.
pub struct MonitoringReconciler {
    repo: Arc<dyn MonitoringRepository>,
    fetcher: Arc<dyn MailboxFetcher>,
    cipher: Cipher,
}

impl std::fmt::Debug for MonitoringReconciler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitoringReconciler")
            .finish_non_exhaustive()
    }
}

impl MonitoringReconciler {
    #[must_use]
    pub fn new(
        repo: Arc<dyn MonitoringRepository>,
        fetcher: Arc<dyn MailboxFetcher>,
        cipher: Cipher,
    ) -> Self {
        Self {
            repo,
            fetcher,
            cipher,
        }
    }

    /// Process every pending probe once. Returns the number reconciled.
    ///
    /// # Errors
    /// Propagates repository errors; per-probe fetch failures are recorded as
    /// events and do not abort the batch.
    pub async fn reconcile_once(&self) -> DomainResult<usize> {
        let pending = self.repo.pending_probes().await?;
        let mut done = 0usize;
        for probe in pending {
            let (account, enc) = match self.repo.account_credentials(probe.account_id).await {
                Ok(v) => v,
                Err(e) => {
                    self.repo
                        .record_event(
                            probe.id,
                            "error",
                            json!({ "stage": "credentials", "error": e.to_string() }),
                        )
                        .await?;
                    continue;
                }
            };
            let password = match self.cipher.decrypt_str(&enc) {
                Ok(p) => p,
                Err(e) => {
                    self.repo
                        .record_event(
                            probe.id,
                            "error",
                            json!({ "stage": "decrypt", "error": e.to_string() }),
                        )
                        .await?;
                    continue;
                }
            };
            let creds = MailboxCredentials {
                host: account.host.clone(),
                port: u16::try_from(account.port).unwrap_or(993),
                username: account.username.clone(),
                password,
            };
            match self.fetcher.fetch_placement(&creds, &probe.token).await {
                Ok((placement, raw)) => {
                    self.repo
                        .set_probe_placement(probe.id, placement.as_str(), raw.as_deref())
                        .await?;
                    self.repo
                        .record_event(
                            probe.id,
                            "placement",
                            json!({ "placement": placement.as_str() }),
                        )
                        .await?;
                    done += 1;
                }
                Err(e) => {
                    self.repo
                        .record_event(
                            probe.id,
                            "error",
                            json!({ "stage": "fetch", "error": e.to_string() }),
                        )
                        .await?;
                }
            }
        }
        Ok(done)
    }
}

/// Supervised worker that reconciles pending probes on a fixed cadence.
pub struct MonitoringWorker {
    reconciler: MonitoringReconciler,
    cadence: Duration,
}

impl std::fmt::Debug for MonitoringWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitoringWorker").finish_non_exhaustive()
    }
}

impl MonitoringWorker {
    #[must_use]
    pub fn new(reconciler: MonitoringReconciler, cadence: Duration) -> Self {
        Self {
            reconciler,
            cadence,
        }
    }
}

#[async_trait]
impl Worker for MonitoringWorker {
    fn name(&self) -> String {
        "monitoring".to_string()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            if let Err(e) = self.reconciler.reconcile_once().await {
                tracing::warn!("monitoring reconcile failed: {e}");
            }
            tokio::time::sleep(self.cadence).await;
        }
    }
}
