//! The `dsn` worker (spec FR-030): consume async DSNs, find out
//! whom they are about, classify, capture the message, and suppress a bad recipient.
//! Ingestion is factored into [`DsnIngestor`] for dependency-injected testing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{
    classify_bounce, decode_verp, dsn_failure_text, dsn_is_final_failure, parse_final_recipient,
    DmarcRepository, DomainResult, IngestEffect, IngestRepository, NewDsn, VerpKey,
};
use iris_redis::StreamMessage;
use tokio::time::Instant;

use crate::dmarc::DmarcIngestor;
use crate::fbl::FblIngestor;
use crate::return_address::ReturnAddressKeys;
use crate::settings::{failure_effect, Failure, SettingsProvider};
use crate::stream_loop::{consume, EntryHandler, Handled, StreamSource};
use crate::{Worker, WorkerContext};
use iris_core::cause_policy::Failed;

/// What [`DsnOutcome::classification`] says of a DMARC report, which is no bounce.
pub const DMARC_REPORT: &str = "dmarc-report";
/// The same of a feedback-loop complaint.
pub const COMPLAINT: &str = "complaint";

/// How the local part of a return address signed here begins.
const OWN_RETURN_PATH: &str = "b+";

/// Result of ingesting one DSN.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DsnOutcome {
    pub recipient: Option<String>,
    pub classification: String,
    pub suppressed: bool,
}

/// How long a bounce waits for the record of its message. After an outage both
/// streams have a backlog, and bounces may well be read first.
const RECORD_WAIT: Duration = Duration::from_secs(300);

/// How much longer waiting entries are remembered when they are not seen again.
const FORGET_AFTER: Duration = Duration::from_secs(3_600);

/// What can prove that a bounce message is genuine.
#[derive(Clone)]
enum Proof {
    /// Nothing: bounces are recorded, but have no effect.
    None,
    /// A return address signed with one of these (spec 004 US1, spec 026).
    Signature(ReturnAddressKeys),
    /// Whoever hands it over was authorised to suppress addresses.
    Caller,
}

/// Whom a bounce message is about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Subject {
    /// Known for certain, so there may be consequences.
    Proven(String),
    /// The return address is genuine, but its message is not in Mail Logs.
    Unrecorded(Option<String>),
    /// Only claimed by the bounce message, which anyone can write.
    Claimed(Option<String>),
}

/// Parses + classifies + captures + auto-suppresses a single DSN.
///
/// A signed return address proves which message bounced, not whom it was sent
/// to: everyone who received a mail knows one. So the recipient is looked up in
/// Mail Logs, and what the bounce message says about it is only recorded.
#[derive(Clone)]
pub struct DsnIngestor {
    repo: Arc<dyn IngestRepository>,
    settings: Arc<SettingsProvider>,
    proof: Proof,
    record_wait: Duration,
    /// Stream entries waiting for the record of their message, since when.
    waiting: Arc<Mutex<HashMap<String, Instant>>>,
    /// Where DMARC reports that arrive on a bounce address go, if anywhere.
    dmarc: Option<DmarcIngestor>,
    /// Where complaints that arrive on a bounce address go, if anywhere.
    complaints: Option<FblIngestor>,
}

impl std::fmt::Debug for DsnIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DsnIngestor").finish_non_exhaustive()
    }
}

impl DsnIngestor {
    /// For bounce messages from the network. They suppress nobody until
    /// [`Self::with_verp_secret`] makes it possible to tell genuine ones.
    #[must_use]
    pub fn new(repo: Arc<dyn IngestRepository>, settings: Arc<SettingsProvider>) -> Self {
        Self {
            repo,
            settings,
            proof: Proof::None,
            record_wait: RECORD_WAIT,
            waiting: Arc::default(),
            dmarc: None,
            complaints: None,
        }
    }

    /// For bounce messages handed over by someone who may suppress addresses. The
    /// recipient is the one encoded in the return address (`x+user=domain@…`).
    #[must_use]
    pub fn trusted(repo: Arc<dyn IngestRepository>, settings: Arc<SettingsProvider>) -> Self {
        Self {
            proof: Proof::Caller,
            ..Self::new(repo, settings)
        }
    }

    /// Accept return addresses signed with `secret`. A bounce to any other
    /// address is recorded but NEVER suppresses anyone (spec 004 SC-002).
    #[must_use]
    pub fn with_verp_secret(self, secret: impl Into<String>, hmac_len: usize) -> Self {
        self.with_keys(ReturnAddressKeys::configured(Some(VerpKey::new(
            secret, hmac_len,
        ))))
    }

    /// The same, for all secrets that this node knows (spec 026).
    #[must_use]
    pub fn with_keys(self, keys: ReturnAddressKeys) -> Self {
        Self {
            proof: Proof::Signature(keys),
            ..self
        }
    }

    /// Keep DMARC aggregate reports that arrive on a bounce address (`rua=mailto:…@<bounce
    /// domain>`) as reports, not as bounces.
    #[must_use]
    pub fn with_dmarc_reports(self, reports: Arc<dyn DmarcRepository>) -> Self {
        Self {
            dmarc: Some(DmarcIngestor::new(reports)),
            ..self
        }
    }

    /// Keep feedback-loop complaints that arrive on a bounce address as complaints.
    #[must_use]
    pub fn with_complaints(self, complaints: FblIngestor) -> Self {
        Self {
            complaints: Some(complaints),
            ..self
        }
    }

    /// What the message was stored as, if it is no bounce: a DMARC report or a complaint.
    /// Mail to a return address of ours is always a bounce, also when it quotes a report.
    async fn kept_as_other(
        &self,
        verp: Option<&str>,
        raw: &str,
    ) -> DomainResult<Option<&'static str>> {
        if verp.is_some_and(|address| address.starts_with(OWN_RETURN_PATH)) {
            return Ok(None);
        }
        if self.kept_as_report(raw).await? {
            return Ok(Some(DMARC_REPORT));
        }
        if self.kept_as_complaint(raw).await? {
            return Ok(Some(COMPLAINT));
        }
        Ok(None)
    }

    async fn kept_as_report(&self, raw: &str) -> DomainResult<bool> {
        let Some(dmarc) = &self.dmarc else {
            return Ok(false);
        };
        // Unpacking takes time, so it stays off the threads that serve everything else.
        let text = raw.to_string();
        let xml =
            tokio::task::spawn_blocking(move || iris_core::dmarc_mail::dmarc_report_xml(&text))
                .await
                .map_err(|e| iris_core::DomainError::internal(format!("unpack report: {e}")))?;
        match xml {
            Some(xml) => dmarc.ingest_xml(&xml).await,
            None => Ok(false),
        }
    }

    async fn kept_as_complaint(&self, raw: &str) -> DomainResult<bool> {
        let Some(complaints) = &self.complaints else {
            return Ok(false);
        };
        if !iris_core::is_complaint(raw) {
            return Ok(false);
        }
        let proven = self.complained_message(raw).await?;
        complaints.ingest_mail(raw, proven).await?;
        Ok(true)
    }

    /// The message (id, recipient) a complaint is about, if a return address in it was
    /// signed here and its message is in Mail Logs.
    async fn complained_message(&self, raw: &str) -> DomainResult<Option<(String, String)>> {
        for address in iris_core::complaint_return_paths(raw) {
            let Some(id) = self.message_id(Some(&address)).await? else {
                continue;
            };
            if let Some(recipient) = self.repo.message_recipient(&id).await? {
                return Ok(Some((id, recipient)));
            }
        }
        Ok(None)
    }

    /// Change how long a bounce waits for the record of its message.
    #[must_use]
    pub fn with_record_wait(self, record_wait: Duration) -> Self {
        Self {
            record_wait,
            ..self
        }
    }

    /// The message that the return address belongs to, if it is genuine.
    async fn message_id(&self, verp: Option<&str>) -> DomainResult<Option<String>> {
        match (&self.proof, verp) {
            (Proof::Signature(keys), Some(address)) => keys.message_id(address).await,
            _ => Ok(None),
        }
    }

    async fn subject(&self, verp: Option<&str>, raw: &str) -> DomainResult<Subject> {
        let claimed = || parse_final_recipient(raw).or_else(|| verp.and_then(decode_verp));
        match &self.proof {
            Proof::Caller => Ok(verp
                .and_then(decode_verp)
                .map_or(Subject::Claimed(None), Subject::Proven)),
            Proof::None => Ok(Subject::Claimed(claimed())),
            Proof::Signature(_) => {
                let Some(message_id) = self.message_id(verp).await? else {
                    return Ok(Subject::Claimed(claimed()));
                };
                let recipient = self.repo.message_recipient(&message_id).await?;
                Ok(recipient.map_or_else(|| Subject::Unrecorded(claimed()), Subject::Proven))
            }
        }
    }

    /// Ingest a raw DSN. `verp` is the envelope return-path, `raw` the whole
    /// message, and `stream_id` the stream entry it came from, so that a
    /// redelivered entry is stored once.
    ///
    /// # Errors
    /// Propagates persistence errors.
    pub async fn ingest(
        &self,
        verp: Option<&str>,
        raw: &str,
        stream_id: Option<&str>,
    ) -> DomainResult<DsnOutcome> {
        if let Some(kind) = self.kept_as_other(verp, raw).await? {
            return Ok(DsnOutcome {
                classification: kind.to_string(),
                ..DsnOutcome::default()
            });
        }
        let subject = self.subject(verp, raw).await?;
        self.store(subject, verp, raw, stream_id).await
    }

    async fn store(
        &self,
        subject: Subject,
        verp: Option<&str>,
        raw: &str,
        stream_id: Option<&str>,
    ) -> DomainResult<DsnOutcome> {
        // Postgres cannot store NUL, and a bounce with one is still a bounce.
        let raw = &raw.replace('\0', "");
        let classification = classify_bounce(raw).to_string();
        let live = self.settings.live().await?;
        let effect = match &subject {
            Subject::Proven(address) if dsn_is_final_failure(raw) => {
                let failure = Failure {
                    address: address.clone(),
                    response: &dsn_failure_text(raw),
                    failed: Failed::Finally { expired: false },
                    hard_reason: format!("dsn:{classification}"),
                    source: "dsn",
                    own: false,
                };
                failure_effect(&live, failure).1
            }
            _ => IngestEffect::None,
        };
        let recipient = match subject {
            Subject::Proven(address) => Some(address),
            Subject::Unrecorded(claimed) | Subject::Claimed(claimed) => claimed,
        };
        let dsn = NewDsn {
            stream_id: stream_id.map(str::to_string),
            verp: verp.map(str::to_string),
            recipient: recipient.clone(),
            classification: classification.clone(),
            raw: raw.to_string(),
            message_id: self.message_id(verp).await?,
        };
        let outcome = self.repo.ingest_dsn(dsn, effect).await?;
        Ok(DsnOutcome {
            recipient,
            classification,
            suppressed: outcome.suppressed,
        })
    }

    /// Whether the entry should wait (longer) for the record of its message.
    fn should_wait(&self, id: &str) -> bool {
        let mut waiting = self.waiting();
        // Entries that another node finished are never seen here again. This one
        // must keep its start time, or it would wait for ever.
        waiting.retain(|other, since| {
            other == id || since.elapsed() < self.record_wait + FORGET_AFTER
        });
        let since = *waiting.entry(id.to_string()).or_insert_with(Instant::now);
        since.elapsed() < self.record_wait
    }

    fn waiting(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        // Every update leaves the map consistent, so a poisoned lock is usable.
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl EntryHandler for DsnIngestor {
    /// Entries carry `verp` and `raw` fields.
    async fn handle(&self, entry: &StreamMessage) -> DomainResult<Handled> {
        let verp = entry.fields.get("verp").map(String::as_str);
        let raw = entry.fields.get("raw").map_or("", String::as_str);
        if let Some(kind) = self.kept_as_other(verp, raw).await? {
            tracing::info!(id = %entry.id, kind, "mail on a bounce address stored, not as a bounce");
            return Ok(Handled::Done);
        }
        let subject = self.subject(verp, raw).await?;
        // Other messages have no consequences, so there is nothing to wait for.
        let unrecorded = matches!(subject, Subject::Unrecorded(_)) && dsn_is_final_failure(raw);
        if unrecorded && self.should_wait(&entry.id) {
            return Ok(Handled::NotYet);
        }
        if unrecorded {
            tracing::info!(id = %entry.id, "bounce without effect: its message is not in Mail Logs");
        }
        self.store(subject, verp, raw, Some(&entry.id)).await?;
        self.waiting().remove(&entry.id);
        Ok(Handled::Done)
    }
}

/// Supervised DSN stream worker.
#[derive(Debug)]
pub struct DsnWorker {
    source: StreamSource,
    ingestor: DsnIngestor,
}

impl DsnWorker {
    #[must_use]
    pub fn new(source: StreamSource, ingestor: DsnIngestor) -> Self {
        Self { source, ingestor }
    }
}

#[async_trait]
impl Worker for DsnWorker {
    fn name(&self) -> String {
        "dsn".to_string()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        consume(&self.source, &self.ingestor, ctx).await
    }
}
