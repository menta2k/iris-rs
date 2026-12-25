//! Diagnostic bundle captured when a scenario fails (spec 005 FR-031, data-model.md:
//! DiagnosticBundle). Secrets registered with the bundle are redacted from every captured
//! artifact before it is written, so a failure dump never leaks key material (FR-029).

const REDACTION: &str = "***REDACTED***";

/// Captured artifacts for one failed scenario, with secret redaction applied on render.
#[derive(Debug, Default)]
pub struct DiagnosticBundle {
    scenario_id: String,
    loaded_policy: Option<String>,
    kumod_log: Option<String>,
    metrics: Option<String>,
    secrets: Vec<String>,
}

impl DiagnosticBundle {
    pub fn new(scenario_id: impl Into<String>) -> Self {
        Self {
            scenario_id: scenario_id.into(),
            ..Default::default()
        }
    }

    /// Register a secret value that must never appear in the rendered bundle.
    pub fn register_secret(&mut self, secret: impl Into<String>) -> &mut Self {
        let s = secret.into();
        if !s.is_empty() {
            self.secrets.push(s);
        }
        self
    }

    pub fn with_loaded_policy(&mut self, policy: impl Into<String>) -> &mut Self {
        self.loaded_policy = Some(policy.into());
        self
    }

    pub fn with_kumod_log(&mut self, log: impl Into<String>) -> &mut Self {
        self.kumod_log = Some(log.into());
        self
    }

    pub fn with_metrics(&mut self, metrics: impl Into<String>) -> &mut Self {
        self.metrics = Some(metrics.into());
        self
    }

    /// Redact every registered secret from a string.
    fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTION);
            }
        }
        out
    }

    /// Render the bundle as a single redacted, human-readable report.
    pub fn render(&self) -> String {
        let mut s = format!("=== diagnostic bundle: {} ===\n", self.scenario_id);
        if let Some(p) = &self.loaded_policy {
            s.push_str("\n--- loaded policy ---\n");
            s.push_str(&self.redact(p));
            s.push('\n');
        }
        if let Some(l) = &self.kumod_log {
            s.push_str("\n--- kumod log ---\n");
            s.push_str(&self.redact(l));
            s.push('\n');
        }
        if let Some(m) = &self.metrics {
            s.push_str("\n--- metrics ---\n");
            s.push_str(&self.redact(m));
            s.push('\n');
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_secret_never_appears_in_render() {
        let secret = "s3cr3t-dkim-key-material";
        let mut b = DiagnosticBundle::new("dkim-sign-verify");
        b.register_secret(secret)
            .with_loaded_policy(format!("key = \"{secret}\"\nselector = sel1"))
            .with_kumod_log(format!("loaded {secret} ok"))
            .with_metrics("delivered 1");
        let out = b.render();
        assert!(!out.contains(secret), "secret leaked into bundle: {out}");
        assert!(out.contains(REDACTION));
        // Non-secret content survives.
        assert!(out.contains("selector = sel1"));
        assert!(out.contains("delivered 1"));
    }

    #[test]
    fn empty_secret_is_ignored() {
        let mut b = DiagnosticBundle::new("x");
        b.register_secret("").with_loaded_policy("hello");
        assert!(b.render().contains("hello"));
    }

    #[test]
    fn multiple_secrets_all_redacted() {
        let mut b = DiagnosticBundle::new("x");
        b.register_secret("AAA")
            .register_secret("BBB")
            .with_kumod_log("AAA then BBB then AAA");
        let out = b.render();
        assert!(!out.contains("AAA"));
        assert!(!out.contains("BBB"));
    }
}
