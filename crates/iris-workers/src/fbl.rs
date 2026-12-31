//! FBL (feedback-loop) ingestion with a provenance-verification gate
//! (spec FR-026). An ARF complaint only auto-suppresses when its loop has been
//! verified, or when neither the loop nor the global settings ask for that; otherwise it is captured but not acted on.

use std::sync::Arc;

use iris_core::{
    parse_arf, DomainResult, FeedbackRepository, NewFeedbackReport, NewSuppression,
    SuppressionRepository,
};

use crate::return_address::ReturnAddressKeys;
use crate::settings::{suppression_ttl, SettingsProvider};

/// Outcome of ingesting one ARF report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FblOutcome {
    pub original_rcpt: Option<String>,
    pub suppressed: bool,
    /// True when suppression was withheld pending loop verification.
    pub withheld_unverified: bool,
}

/// Parses ARF, records the report, and conditionally suppresses the recipient.
#[derive(Clone)]
pub struct FblIngestor {
    feedback: Arc<dyn FeedbackRepository>,
    suppressions: Arc<dyn SuppressionRepository>,
    settings: Arc<SettingsProvider>,
    keys: ReturnAddressKeys,
}

impl std::fmt::Debug for FblIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FblIngestor").finish_non_exhaustive()
    }
}

impl FblIngestor {
    #[must_use]
    pub fn new(
        feedback: Arc<dyn FeedbackRepository>,
        suppressions: Arc<dyn SuppressionRepository>,
        settings: Arc<SettingsProvider>,
    ) -> Self {
        Self {
            feedback,
            suppressions,
            settings,
            keys: ReturnAddressKeys::default(),
        }
    }

    /// Find out from signed return addresses which message a complaint is about.
    #[must_use]
    pub fn with_keys(self, keys: ReturnAddressKeys) -> Self {
        Self { keys, ..self }
    }

    /// A complaint that arrived by mail. Anybody can write one, so it suppresses only when
    /// `proven` names the message (id, recipient) that a signed return address in it
    /// belongs to; then that recipient is suppressed, whoever the complaint claims.
    ///
    /// # Errors
    /// Propagates persistence errors.
    pub async fn ingest_mail(
        &self,
        raw: &str,
        proven: Option<(String, String)>,
    ) -> DomainResult<FblOutcome> {
        let arf = parse_arf(raw);
        let verified = proven.is_some();
        let (message_id, rcpt) = match proven {
            Some((id, recipient)) => (Some(id), Some(recipient)),
            None => (None, arf.original_rcpt),
        };
        self.feedback
            .record_report(NewFeedbackReport {
                feedback_type: arf.feedback_type,
                original_rcpt: rcpt.clone(),
                user_agent: arf.user_agent,
                verified,
                // Postgres cannot store NUL.
                raw: raw.replace('\0', ""),
                message_id,
            })
            .await?;
        let mut outcome = FblOutcome {
            original_rcpt: rcpt.clone(),
            ..Default::default()
        };
        match rcpt {
            Some(address) if verified => {
                let settings = self.settings.current().await?;
                self.suppress(address, &settings).await?;
                outcome.suppressed = true;
            }
            Some(_) => outcome.withheld_unverified = true,
            None => {}
        }
        Ok(outcome)
    }

    async fn suppress(
        &self,
        address: String,
        settings: &iris_core::entity::GlobalSettings,
    ) -> DomainResult<()> {
        self.suppressions
            .upsert(NewSuppression {
                address,
                mailclass: String::new(),
                reason: "fbl-complaint".into(),
                source: "fbl".into(),
                ttl_secs: suppression_ttl(settings),
            })
            .await?;
        Ok(())
    }

    /// Ingest a raw ARF message.
    ///
    /// # Errors
    /// Propagates persistence errors.
    pub async fn ingest(&self, raw: &str) -> DomainResult<FblOutcome> {
        let arf = parse_arf(raw);
        let rcpt = arf.original_rcpt.clone();

        // Resolve the loop by the recipient's domain to apply its verification gate.
        let domain = rcpt
            .as_deref()
            .and_then(|r| r.split('@').nth(1))
            .unwrap_or("");
        let loops = self.feedback.list_loops().await?;
        let gate = loops.iter().find(|l| l.domain == domain);
        // The global setting asks for a verified loop whatever the loop says, so a
        // complaint from an unknown source counts as unverified too.
        let settings = self.settings.current().await?;
        let verified = if settings.fbl_require_verification {
            gate.is_some_and(|l| l.verified)
        } else {
            gate.is_none_or(|l| !l.require_verification || l.verified)
        };

        let message_id = match &arf.original_mail_from {
            Some(address) => self.keys.message_id(address).await?,
            None => None,
        };
        self.feedback
            .record_report(NewFeedbackReport {
                feedback_type: arf.feedback_type,
                original_rcpt: rcpt.clone(),
                user_agent: arf.user_agent,
                verified,
                raw: raw.to_string(),
                message_id,
            })
            .await?;

        let mut outcome = FblOutcome {
            original_rcpt: rcpt.clone(),
            ..Default::default()
        };
        if let Some(addr) = rcpt {
            if verified {
                self.suppress(addr, &settings).await?;
                outcome.suppressed = true;
            } else {
                outcome.withheld_unverified = true;
            }
        }
        Ok(outcome)
    }
}
