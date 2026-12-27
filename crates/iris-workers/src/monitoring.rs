//! Inbox probes (spec 010 US2): mails queued probes through KumoMTA and looks for
//! sent ones in their mailbox. Passwords are decrypted only in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt};
use iris_core::repo::{DkimRepository, InjectionRepository};
use iris_core::{DomainError, DomainResult, MonitoringProbe, MonitoringRepository, ProbeStep};
use iris_monitoring::{MailboxCredentials, MailboxFetcher};
use iris_mta::{text_message, Submission, Submitter, TextMessage};
use iris_secrets::Cipher;
use serde_json::json;
use uuid::Uuid;

use crate::leader_only::Job;

const INTERVAL: Duration = Duration::from_secs(60);
/// Mailboxes that are read at the same time.
const ACCOUNTS_AT_ONCE: usize = 5;
/// A probe that has not arrived by then counts as missing.
const EXPIRE_AFTER_HOURS: i64 = 24;

/// What probes are sent and found with.
#[derive(Clone)]
pub struct ProbeServices {
    pub repo: Arc<dyn MonitoringRepository>,
    pub fetcher: Arc<dyn MailboxFetcher>,
    pub submitter: Arc<dyn Submitter>,
    pub dkim: Arc<dyn DkimRepository>,
    pub cipher: Cipher,
    /// Set if the mail server asks for a password: probes use the first enabled one.
    pub injection: Option<Arc<dyn InjectionRepository>>,
    /// Empty: `probe@` the first DKIM domain.
    pub sender: String,
    /// The mailboxes are not real, so the mail server need not be either.
    pub simulated: bool,
}

impl std::fmt::Debug for ProbeServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeServices").finish_non_exhaustive()
    }
}

/// Moves probes along, once a minute.
pub struct ProbeJob {
    services: ProbeServices,
    /// The current error per probe, so that it is recorded once and not every minute.
    errors: Mutex<HashMap<Uuid, String>>,
}

impl std::fmt::Debug for ProbeJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeJob").finish_non_exhaustive()
    }
}

#[async_trait]
impl Job for ProbeJob {
    fn name(&self) -> String {
        "monitoring".into()
    }

    fn interval(&self) -> Duration {
        INTERVAL
    }

    async fn tick(&self) -> DomainResult<()> {
        let mut accounts: HashMap<Uuid, Vec<MonitoringProbe>> = HashMap::new();
        for probe in self.services.repo.open_probes().await? {
            if probe.status == "queued" {
                self.send(&probe).await?;
            } else {
                accounts.entry(probe.account_id).or_default().push(probe);
            }
        }
        let look = accounts
            .into_iter()
            .map(|(account, probes)| self.look(account, probes));
        futures::stream::iter(look)
            .buffer_unordered(ACCOUNTS_AT_ONCE)
            .try_collect::<()>()
            .await
    }
}

impl ProbeJob {
    #[must_use]
    pub fn new(services: ProbeServices) -> Self {
        Self {
            services,
            errors: Mutex::default(),
        }
    }

    async fn send(&self, probe: &MonitoringProbe) -> DomainResult<()> {
        let repo = &self.services.repo;
        let (step, event, detail) = match self.submit(probe).await {
            Ok(from) => (ProbeStep::Sent, "sent", json!({ "from": from })),
            // The mail server may be back in a minute.
            Err(e) if e.kind() == iris_core::ErrorKind::Dependency => {
                let error = e.message;
                if probe.sent_at < expiry() {
                    (ProbeStep::Failed, "error", json!({ "error": error }))
                } else {
                    return self.note(&[probe.id], &error).await;
                }
            }
            Err(e) => (ProbeStep::Failed, "error", json!({ "error": e.message })),
        };
        self.errors.lock().expect("errors lock").remove(&probe.id);
        if repo.advance_probe(probe.id, step).await? {
            repo.record_event(probe.id, event, detail).await?;
        }
        Ok(())
    }

    /// Mail the probe. Returns the sender.
    async fn submit(&self, probe: &MonitoringProbe) -> DomainResult<String> {
        let s = &self.services;
        let (account, _) = s.repo.account_credentials(probe.account_id).await?;
        let to = account.username;
        if !to.contains('@') {
            return Err(DomainError::validation(format!(
                "the user name {to:?} of the mailbox is not an email address, so there is \
                 nowhere to send a probe"
            )));
        }
        let sender = self.sender().await?;
        let message = text_message(&TextMessage {
            from: &sender,
            to: &to,
            subject: &probe.subject,
            id: &probe.token,
            body: "This message checks where mail from this server arrives.\r\n\
                   It was sent by Iris and needs no answer.\r\n",
        })?;
        let receipt = s
            .submitter
            .submit(&Submission {
                sender: sender.clone(),
                recipients: vec![to],
                message,
                credentials: self.mail_credentials().await?,
            })
            .await?;
        if receipt.simulated && !s.simulated {
            return Err(DomainError::validation(
                "the mail server is simulated, so nothing was sent",
            ));
        }
        match receipt.rejected.first() {
            None => Ok(sender),
            Some(r) if r.permanent => Err(DomainError::rejected(r.reason.clone())),
            Some(r) => Err(DomainError::dependency(r.reason.clone())),
        }
    }

    /// What to sign in to the mail server with, if that is needed.
    async fn mail_credentials(&self) -> DomainResult<Option<(String, String)>> {
        let Some(injection) = &self.services.injection else {
            return Ok(None);
        };
        let missing =
            || DomainError::validation("sending needs an enabled credential in Injection API");
        let all = injection.list().await?;
        let first = all.iter().find(|c| c.enabled).ok_or_else(missing)?;
        let material = injection.auth_material(&first.username).await?;
        let password_enc = material.ok_or_else(missing)?.password_enc;
        let password = self.services.cipher.decrypt_str(&password_enc)?;
        Ok(Some((first.username.clone(), password)))
    }

    async fn sender(&self) -> DomainResult<String> {
        let configured = self.services.sender.trim();
        if !configured.is_empty() {
            return Ok(configured.to_string());
        }
        let domains = self.services.dkim.list().await?;
        domains
            .iter()
            .filter(|d| d.enabled)
            .map(|d| format!("probe@{}", d.domain))
            .min()
            .ok_or_else(|| {
                DomainError::validation(
                    "there is no domain to send from: add a DKIM domain, or set \
                     integrations.probe_sender",
                )
            })
    }

    /// Look for all sent probes of one account. Its errors do not stop the others.
    async fn look(&self, account: Uuid, probes: Vec<MonitoringProbe>) -> DomainResult<()> {
        let repo = &self.services.repo;
        let tokens: Vec<_> = probes.iter().map(|p| p.token.clone()).collect();
        let ids: Vec<_> = probes.iter().map(|p| p.id).collect();
        let found = match self.find(account, &tokens).await {
            Ok(found) => {
                self.recovered(&ids).await?;
                found
            }
            Err(e) => {
                self.note(&ids, &e.message).await?;
                vec![]
            }
        };
        for probe in &probes {
            let (step, event, placement) = match found.iter().find(|f| f.token == probe.token) {
                Some(arrival) => {
                    let placement = arrival.placement.as_str();
                    let raw = arrival.raw.clone();
                    (
                        ProbeStep::Fetched { placement, raw },
                        "placement",
                        placement,
                    )
                }
                None if probe.sent_at < expiry() => (ProbeStep::Expired, "expired", "missing"),
                None => continue,
            };
            if repo.advance_probe(probe.id, step).await? {
                repo.record_event(probe.id, event, json!({ "placement": placement }))
                    .await?;
            }
        }
        Ok(())
    }

    async fn find(
        &self,
        account: Uuid,
        tokens: &[String],
    ) -> DomainResult<Vec<iris_monitoring::Arrival>> {
        let s = &self.services;
        let (account, password_enc) = s.repo.account_credentials(account).await?;
        let credentials = MailboxCredentials {
            port: u16::try_from(account.port)
                .map_err(|_| DomainError::validation("the mailbox has an invalid port"))?,
            password: s.cipher.decrypt_str(&password_enc)?,
            protocol: account.protocol,
            host: account.host,
            username: account.username,
        };
        s.fetcher.find(&credentials, tokens).await
    }

    /// Record an error for probes that did not have it already.
    async fn note(&self, probes: &[Uuid], error: &str) -> DomainResult<()> {
        for id in probes {
            let known = self
                .errors
                .lock()
                .expect("errors lock")
                .insert(*id, error.to_string());
            if known.as_deref() != Some(error) {
                tracing::warn!(probe = %id, "inbox probe: {error}");
                self.services
                    .repo
                    .record_event(*id, "error", json!({ "error": error }))
                    .await?;
            }
        }
        Ok(())
    }

    async fn recovered(&self, probes: &[Uuid]) -> DomainResult<()> {
        for id in probes {
            let known = self.errors.lock().expect("errors lock").remove(id);
            if known.is_some() {
                self.services
                    .repo
                    .record_event(*id, "recovered", json!({}))
                    .await?;
            }
        }
        Ok(())
    }
}

fn expiry() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() - chrono::Duration::hours(EXPIRE_AFTER_HOURS)
}
