//! `iris-llm` — optional LLM assistance for monitoring + classification (US6,
//! spec FR-035). The control plane MUST run with no LLM configured, so every
//! entry point degrades gracefully: when absent, analysis simply returns
//! `None` and callers proceed without it.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// A header spam-analysis verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeaderAnalysis {
    /// 0.0 (clean) .. 1.0 (spam).
    pub spam_score: f32,
    /// Short human-readable rationale.
    pub summary: String,
}

/// A subject-classification verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubjectClass {
    pub label: String,
    pub confidence: f32,
}

/// Optional LLM analysis. Implementations MUST be side-effect-free on absence.
#[async_trait]
pub trait LlmAnalyzer: Send + Sync {
    /// Analyze raw message headers for spam signals. `None` = unavailable.
    async fn analyze_headers(&self, headers: &str) -> Option<HeaderAnalysis>;
    /// Classify a subject line. `None` = unavailable.
    async fn classify_subject(&self, subject: &str) -> Option<SubjectClass>;
}

/// The no-op analyzer used when no LLM is configured. Always returns `None`.
#[derive(Debug, Default, Clone)]
pub struct NoLlm;

#[async_trait]
impl LlmAnalyzer for NoLlm {
    async fn analyze_headers(&self, _headers: &str) -> Option<HeaderAnalysis> {
        None
    }
    async fn classify_subject(&self, _subject: &str) -> Option<SubjectClass> {
        None
    }
}

/// Configuration for an HTTP-backed analyzer. Built from env/global settings;
/// `from_env` returns `None` (→ [`NoLlm`]) when the key is absent.
#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub endpoint: String,
    pub api_key: String,
    pub model: String,
}

impl LlmConfig {
    /// Read config from the environment. Absent key ⇒ `None` (graceful absence).
    #[must_use]
    pub fn from_env() -> Option<Self> {
        let api_key = std::env::var("IRIS_LLM_API_KEY")
            .ok()
            .filter(|k| !k.is_empty())?;
        Some(Self {
            endpoint: std::env::var("IRIS_LLM_ENDPOINT")
                .unwrap_or_else(|_| "https://api.anthropic.com/v1/messages".to_string()),
            api_key,
            model: std::env::var("IRIS_LLM_MODEL")
                .unwrap_or_else(|_| "claude-haiku-5-5".to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_llm_returns_none() {
        let llm = NoLlm;
        assert!(llm.analyze_headers("Subject: hi").await.is_none());
        assert!(llm.classify_subject("hello").await.is_none());
    }
}

#[cfg(test)]
mod from_env_tests {
    use super::*;

    #[tokio::test]
    async fn header_analysis_serde_roundtrips() {
        let a = HeaderAnalysis {
            spam_score: 0.8,
            summary: "suspicious".into(),
        };
        let json = serde_json::to_string(&a).unwrap();
        let back: HeaderAnalysis = serde_json::from_str(&json).unwrap();
        assert_eq!(a, back);
        let c = SubjectClass {
            label: "promo".into(),
            confidence: 0.9,
        };
        let back: SubjectClass = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(c, back);
    }
}
