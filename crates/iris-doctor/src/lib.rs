//! `iris-doctor` — the report model for the `iris doctor` diagnostics command.
//!
//! This crate is deliberately **pure and I/O-free**: it defines the health
//! vocabulary ([`Health`]), a single component result ([`Check`]), and the
//! aggregate [`Report`] with its rendering (human text + JSON) and overall
//! verdict / process exit code. The actual probing of Postgres, Valkey, kumod,
//! the cluster, etc. lives in the `iris` binary, which assembles [`Check`]s and
//! hands them here. Keeping the model separate makes the verdict logic and
//! rendering unit-testable without any live infrastructure.

use serde::{Deserialize, Serialize};

/// A component's health, ordered least-to-most severe: `Ok < Warn < Fail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    /// The component is healthy.
    Ok,
    /// The component works but something needs attention (degraded, stale, or a
    /// soft dependency is unavailable).
    Warn,
    /// The component is unhealthy — a hard dependency is down or misconfigured.
    Fail,
}

impl Health {
    /// Short uppercase label, e.g. for a status column.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Health::Ok => "OK",
            Health::Warn => "WARN",
            Health::Fail => "FAIL",
        }
    }

    /// ANSI color code (foreground) for terminal rendering.
    const fn ansi(self) -> &'static str {
        match self {
            Health::Ok => "32",   // green
            Health::Warn => "33", // yellow
            Health::Fail => "31", // red
        }
    }
}

/// One component's diagnostic result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Check {
    /// Component identifier, e.g. `"postgres"`, `"valkey"`, `"kumod"`, `"cluster"`.
    pub component: String,
    /// The component's health.
    pub health: Health,
    /// A one-line human summary.
    pub summary: String,
    /// Ordered key/value facts (version, counts, addresses, …). Never secrets.
    pub details: Vec<(String, String)>,
}

impl Check {
    /// Build a check with an explicit health (for callers that compute the
    /// verdict as they probe). [`Check::ok`]/[`warn`](Check::warn)/[`fail`](Check::fail)
    /// are shorthands for the fixed cases.
    #[must_use]
    pub fn new(component: impl Into<String>, health: Health, summary: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            health,
            summary: summary.into(),
            details: Vec::new(),
        }
    }

    /// A healthy check.
    #[must_use]
    pub fn ok(component: impl Into<String>, summary: impl Into<String>) -> Self {
        Self::new(component, Health::Ok, summary)
    }

    /// A degraded check (works, needs attention).
    #[must_use]
    pub fn warn(component: impl Into<String>, summary: impl Into<String>) -> Self {
        Self::new(component, Health::Warn, summary)
    }

    /// An unhealthy check.
    #[must_use]
    pub fn fail(component: impl Into<String>, summary: impl Into<String>) -> Self {
        Self::new(component, Health::Fail, summary)
    }

    /// Attach a key/value fact (builder-style, immutable). Keep values free of
    /// secrets — a doctor report is meant to be shareable.
    #[must_use]
    pub fn detail(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.details.push((key.into(), value.into()));
        self
    }
}

/// The assembled diagnostic report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    /// When the report was produced (RFC 3339), supplied by the caller so this
    /// crate stays clock-free and testable.
    pub generated_at: String,
    /// The node this report was produced on (its configured cluster node id).
    pub node: String,
    /// All component checks, in presentation order.
    pub checks: Vec<Check>,
}

impl Report {
    /// Build a report from its checks.
    #[must_use]
    pub fn new(
        node: impl Into<String>,
        generated_at: impl Into<String>,
        checks: Vec<Check>,
    ) -> Self {
        Self {
            generated_at: generated_at.into(),
            node: node.into(),
            checks,
        }
    }

    /// The overall verdict: the worst health across all checks (`Ok` if empty).
    #[must_use]
    pub fn overall(&self) -> Health {
        self.checks
            .iter()
            .map(|c| c.health)
            .max()
            .unwrap_or(Health::Ok)
    }

    /// Process exit code: non-zero (`1`) if any check failed, else `0`. A `Warn`
    /// alone does not fail the command (it is advisory).
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        i32::from(self.overall() == Health::Fail)
    }

    /// Render a human-readable report. When `color`, status labels are ANSI-colored.
    #[must_use]
    pub fn render_text(&self, color: bool) -> String {
        let paint = |h: Health, s: &str| {
            if color {
                format!("\u{1b}[{}m{}\u{1b}[0m", h.ansi(), s)
            } else {
                s.to_string()
            }
        };
        let mut out = String::new();
        out.push_str(&format!(
            "iris doctor — node {} — {}\n",
            self.node, self.generated_at
        ));
        out.push_str(&format!(
            "overall: {}\n\n",
            paint(self.overall(), self.overall().label())
        ));
        for c in &self.checks {
            out.push_str(&format!(
                "[{:>4}] {:<12} {}\n",
                paint(c.health, c.health.label()),
                c.component,
                c.summary
            ));
            for (k, v) in &c.details {
                out.push_str(&format!("         - {k}: {v}\n"));
            }
        }
        out
    }

    /// Render the report as JSON for machine consumption.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let checks: Vec<serde_json::Value> = self
            .checks
            .iter()
            .map(|c| {
                let mut details = serde_json::Map::new();
                for (k, v) in &c.details {
                    details.insert(k.clone(), serde_json::Value::String(v.clone()));
                }
                serde_json::json!({
                    "component": c.component,
                    "health": c.health,
                    "summary": c.summary,
                    "details": serde_json::Value::Object(details),
                })
            })
            .collect();
        serde_json::json!({
            "generated_at": self.generated_at,
            "node": self.node,
            "overall": self.overall(),
            "exit_code": self.exit_code(),
            "checks": checks,
        })
    }
}
