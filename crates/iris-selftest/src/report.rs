//! Transient result model for a self-test run. See specs/006-tools-self-test/data-model.md.
//!
//! Every type serializes to the exact wire shape in contracts/self-test-api.yaml. Secrets never
//! appear here: `observed` carries only public DNS facts, configured public keys, and certificate
//! metadata — never private key material (constitution VIII).

use chrono::{DateTime, Utc};
use serde::Serialize;

/// Outcome of one individual check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
    Unknown,
}

/// The category a check belongs to (presentation grouping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckCategory {
    Dns,
    Dkim,
    Spf,
    Dmarc,
    Tls,
    Routing,
    Services,
}

/// Rolled-up system verdict across all results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AggregateVerdict {
    Healthy,
    Warnings,
    Failures,
}

/// One diagnostic outcome. Construct via the status helpers so the invariant
/// "status != pass ⇒ hint is present" holds by construction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckResult {
    pub category: CheckCategory,
    pub target_label: String,
    pub check_name: String,
    pub status: CheckStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl CheckResult {
    /// A passing result (no hint required; observed optional).
    pub fn pass(
        category: CheckCategory,
        target_label: impl Into<String>,
        check_name: impl Into<String>,
        observed: Option<String>,
    ) -> Self {
        Self {
            category,
            target_label: target_label.into(),
            check_name: check_name.into(),
            status: CheckStatus::Pass,
            observed,
            hint: None,
        }
    }

    /// A non-passing result. A hint is MANDATORY (FR-010); callers pass a concrete remediation.
    pub fn non_pass(
        category: CheckCategory,
        target_label: impl Into<String>,
        check_name: impl Into<String>,
        status: CheckStatus,
        observed: Option<String>,
        hint: impl Into<String>,
    ) -> Self {
        debug_assert!(status != CheckStatus::Pass, "non_pass called with Pass");
        Self {
            category,
            target_label: target_label.into(),
            check_name: check_name.into(),
            status,
            observed,
            hint: Some(hint.into()),
        }
    }

    pub fn warn(
        category: CheckCategory,
        target_label: impl Into<String>,
        check_name: impl Into<String>,
        observed: Option<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::non_pass(
            category,
            target_label,
            check_name,
            CheckStatus::Warn,
            observed,
            hint,
        )
    }

    pub fn fail(
        category: CheckCategory,
        target_label: impl Into<String>,
        check_name: impl Into<String>,
        observed: Option<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::non_pass(
            category,
            target_label,
            check_name,
            CheckStatus::Fail,
            observed,
            hint,
        )
    }

    pub fn unknown(
        category: CheckCategory,
        target_label: impl Into<String>,
        check_name: impl Into<String>,
        observed: Option<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::non_pass(
            category,
            target_label,
            check_name,
            CheckStatus::Unknown,
            observed,
            hint,
        )
    }
}

/// Per-category tally.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub pass: u32,
    pub warn: u32,
    pub fail: u32,
    pub unknown: u32,
}

impl Counts {
    pub fn tally(results: &[CheckResult]) -> Self {
        let mut c = Counts::default();
        for r in results {
            match r.status {
                CheckStatus::Pass => c.pass += 1,
                CheckStatus::Warn => c.warn += 1,
                CheckStatus::Fail => c.fail += 1,
                CheckStatus::Unknown => c.unknown += 1,
            }
        }
        c
    }
}

/// Results for one category, or an explicit "nothing to check" when none were configured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckGroup {
    pub category: CheckCategory,
    pub results: Vec<CheckResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty_reason: Option<String>,
}

/// The full report returned by one self-test run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SelfTestReport {
    pub verdict: AggregateVerdict,
    pub generated_at: DateTime<Utc>,
    pub duration_ms: u64,
    pub counts: Counts,
    pub groups: Vec<CheckGroup>,
}

/// Roll up a verdict from a flat set of results: any Fail → Failures; else any Warn/Unknown →
/// Warnings; else (including an empty set) → Healthy. See data-model.md AggregateVerdict.
pub fn verdict_of<'a>(results: impl IntoIterator<Item = &'a CheckResult>) -> AggregateVerdict {
    let mut any_warnish = false;
    for r in results {
        match r.status {
            CheckStatus::Fail => return AggregateVerdict::Failures,
            CheckStatus::Warn | CheckStatus::Unknown => any_warnish = true,
            CheckStatus::Pass => {}
        }
    }
    if any_warnish {
        AggregateVerdict::Warnings
    } else {
        AggregateVerdict::Healthy
    }
}
