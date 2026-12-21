//! FBL (feedback-loop) ingestion with a provenance-verification gate
//! (spec FR-026). An ARF complaint only auto-suppresses when its loop is either
//! not gated or has been verified; otherwise it is captured but not acted on.

use std::sync::Arc;

use iris_core::{
    parse_arf, DomainResult, FeedbackRepository, NewSuppression, SuppressionRepository,
};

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
    ) -> Self {
        Self {
            feedback,
            suppressions,
        }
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
        let verified = gate.is_none_or(|l| !l.require_verification || l.verified);

        self.feedback
            .record_report(
                arf.feedback_type.as_deref(),
                rcpt.as_deref(),
                arf.user_agent.as_deref(),
                verified,
                raw,
            )
            .await?;

        let mut outcome = FblOutcome {
            original_rcpt: rcpt.clone(),
            ..Default::default()
        };
        if let Some(addr) = rcpt {
            if verified {
                self.suppressions
                    .upsert(NewSuppression {
                        address: addr,
                        mailclass: String::new(),
                        reason: "fbl-complaint".into(),
                        source: "fbl".into(),
                        ttl_secs: None,
                    })
                    .await?;
                outcome.suppressed = true;
            } else {
                outcome.withheld_unverified = true;
            }
        }
        Ok(outcome)
    }
}
