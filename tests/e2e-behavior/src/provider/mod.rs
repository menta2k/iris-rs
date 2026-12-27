//! Environment provider abstraction (spec 005, data-model.md + contracts/provider-contract.md).
//!
//! A provider knows how to bring an iris+kumod environment up, inject traffic, force
//! failures, and read side effects. Scenarios depend only on this trait, never on docker
//! or SSH directly (FR-024, FR-025, FR-026). Methods are synchronous; async implementations
//! block on their own runtime so `libtest-mimic` trial functions stay sync.

use std::collections::BTreeSet;
use std::fmt;

pub mod compose;
pub mod ssh;
pub mod stub;

/// A discrete capability a provider may or may not offer. A scenario lists the capabilities
/// it needs; the runner skips (never fails) a scenario whose capabilities are absent (FR-027).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
    /// A real kumod process is present and reloadable (not just rendered policy).
    RealKumod,
    /// More than one node (cluster pass).
    MultiNode,
    /// A SOCKS5 proxy egress path is available.
    SocksProxy,
    /// An rspamd scanner is reachable and can be made unreachable.
    Rspamd,
    /// Maildir files can be read back from the delivery host.
    MaildirRead,
    /// A webhook receiver captures inbound webhook deliveries.
    WebhookReceiver,
    /// Valkey/Redis keys can be read (suppression, dedup).
    ValkeyRead,
    /// Postgres rows can be read (bounce outcomes, config_state).
    PostgresRead,
    /// kumod `/metrics` is scrapeable.
    MetricsRead,
    /// kumod logs can be tailed.
    LogRead,
    /// DNS entries (e.g. a DKIM selector TXT) can be published for verification.
    DnsControl,
    /// A dependency host (e.g. Postgres) can be forced down and restored.
    FaultInjectHostDown,
    /// The TLS mode actually negotiated on the wire can be observed.
    TlsInspect,
    /// The environment has VERP enabled (sender rewrite + bounce-domain capture active).
    VerpEnabled,
    /// The kumod build exposes a working DKIM signer (e.g. `kumo.dkim.rsa_sha256`), so an
    /// iris-generated DKIM-signing policy loads and signs instead of erroring.
    DkimSigner,
    /// The stack is configured with rspamd scan enrichment ON (header stamping and/or a
    /// result-row stream), so a scan produces an observable artifact. The default e2e-mail stack
    /// runs rspamd in report mode with no result stream, so it does NOT advertise this.
    ScanEnrichment,
    /// Scanner-down fail-open can actually be observed in-window: mail is delivered promptly while
    /// the scanner is unreachable. The default stack does NOT satisfy this — its rspamd HTTP client
    /// has no timeout, so a stopped (hanging) scanner stalls reception past the window; see the
    /// fail-open FINDING. Advertised only when the operator asserts a fast-failing scanner-down.
    FailOpenScan,
    /// The stack can exercise listener SMTP AUTH: the kumod build accepts
    /// `smtp_auth_mechanisms_without_tls` and the credential-materialization wiring
    /// (0600 env file sourced into kumod) is in place. Advertised only on opt-in,
    /// since it reconfigures and restarts the shared submission listener.
    SmtpAuth,
    /// Iris hands injected messages to the listener with SMTP authentication.
    Injection,
}

impl Capability {
    /// Stable lowercase token used in scenario tags and skip messages.
    pub fn token(self) -> &'static str {
        match self {
            Capability::RealKumod => "real-kumod",
            Capability::MultiNode => "multi-node",
            Capability::SocksProxy => "socks-proxy",
            Capability::Rspamd => "rspamd",
            Capability::MaildirRead => "maildir-read",
            Capability::WebhookReceiver => "webhook-receiver",
            Capability::ValkeyRead => "valkey-read",
            Capability::PostgresRead => "postgres-read",
            Capability::MetricsRead => "metrics-read",
            Capability::LogRead => "log-read",
            Capability::DnsControl => "dns-control",
            Capability::FaultInjectHostDown => "fault-inject-host-down",
            Capability::TlsInspect => "tls-inspect",
            Capability::VerpEnabled => "verp-enabled",
            Capability::DkimSigner => "dkim-signer",
            Capability::ScanEnrichment => "scan-enrichment",
            Capability::FailOpenScan => "fail-open-scan",
            Capability::SmtpAuth => "smtp-auth",
            Capability::Injection => "injection",
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.token())
    }
}

/// A set of capabilities a provider advertises, or a scenario requires.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapabilitySet(BTreeSet<Capability>);

impl CapabilitySet {
    pub fn new() -> Self {
        Self(BTreeSet::new())
    }

    pub fn with(mut self, cap: Capability) -> Self {
        self.0.insert(cap);
        self
    }

    pub fn contains(&self, cap: Capability) -> bool {
        self.0.contains(&cap)
    }

    /// Does this set satisfy every capability in `required`?
    pub fn satisfies(&self, required: &[Capability]) -> bool {
        required.iter().all(|c| self.0.contains(c))
    }

    /// The capabilities in `required` that this set is missing (sorted, deduped).
    pub fn missing(&self, required: &[Capability]) -> Vec<Capability> {
        let mut m: Vec<Capability> = required
            .iter()
            .copied()
            .filter(|c| !self.0.contains(c))
            .collect();
        m.sort();
        m.dedup();
        m
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<Capability> for CapabilitySet {
    fn from_iter<I: IntoIterator<Item = Capability>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

/// Errors a provider operation can return.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// The operation needs a capability this provider does not offer; the runner turns this
    /// into a scenario skip, never a failure (FR-027).
    #[error("capability absent: {0}")]
    CapabilityAbsent(Capability),
    /// The environment could not be brought up / torn down / driven.
    #[error("environment error: {0}")]
    Environment(String),
    /// An observation could not be read although the capability is present.
    #[error("observation error: {0}")]
    Observation(String),
}

/// Network endpoints a running environment exposes. One entry per node (index 0 = node 1).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// iris REST API base URLs, one per node (e.g. `http://127.0.0.1:8092/api/v1`).
    pub iris_api: Vec<String>,
    /// SMTP injection endpoint `host:port`.
    pub smtp_inject: String,
    /// HTTP injection endpoint (message submission over HTTP), if any.
    pub http_inject: Option<String>,
}

/// A side effect a scenario reads back from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    /// kumod `/metrics` sample: label → value (parsed, selected keys).
    Metric { name: String, value: i64 },
    /// A substring was (or was not) found in kumod logs.
    LogMatch { pattern: String, found: bool },
    /// A maildir file: its templated path and octal mode (e.g. 0o600).
    MaildirFile {
        path: String,
        mode: u32,
        dir_mode: u32,
    },
    /// A captured webhook delivery: header map (lowercased) + body length.
    Webhook {
        signature_valid: bool,
        body_len: usize,
        content_type: String,
        attempts: usize,
    },
    /// A Valkey key's presence and (optional) value.
    ValkeyKey { key: String, present: bool },
    /// A Postgres scalar read.
    PostgresScalar { column: String, value: String },
    /// The policy kumod actually loaded, as a checksum.
    LoadedPolicyChecksum(String),
    /// A single delivered message's observed wire facts (from the controllable sink's record).
    WireRecord {
        ehlo: Option<String>,
        source_ip: Option<String>,
        mail_from: Option<String>,
        tls: Option<String>,
    },
    /// The full raw DATA (headers + body) a delivered message carried, as the sink recorded it.
    Message { data: String },
    /// The delivery sink's concurrency high-water mark + total deliveries since reset.
    SinkConcurrency { max_concurrent: u32, total: u32 },
}

/// The SMTP stage at which the controllable sink applies a programmed response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Rcpt,
    Data,
}

impl Stage {
    pub fn token(self) -> &'static str {
        match self {
            Stage::Rcpt => "rcpt",
            Stage::Data => "data",
        }
    }
}

/// A failure the scenario asks the provider to inject (data-model.md: FailureInjection).
#[derive(Debug, Clone, PartialEq)]
pub enum FailureInjection {
    /// Program the controllable SMTP sink to answer `code message` for `recipient` at `stage`
    /// (maps 1:1 to the sink's `POST /behavior`). A 5xx code drives a permanent bounce; a 4xx
    /// drives a transient retry.
    SinkResponse {
        recipient: String,
        stage: Stage,
        code: u16,
        message: String,
    },
    /// Make the rspamd scanner unreachable (fail-open test; requires Rspamd).
    ScannerDown,
    /// Take the Postgres host down (requires FaultInjectHostDown).
    PostgresDown,
    /// Program the rspamd scanner's verdict (score/action/symbol) for the next scans
    /// (requires Rspamd). Not strictly a failure — also used to drive enrichment.
    ScannerVerdict {
        action: String,
        score: f64,
        symbol: String,
    },
    /// Program the webhook receiver to answer the next `count` POSTs with a non-2xx (503),
    /// recording each attempt, then succeed — drives the retry-on-non-2xx test (requires
    /// WebhookReceiver). `count: 0` clears the program.
    WebhookFailFirst { count: u32 },
    /// Make the delivery sink dwell `ms` milliseconds before accepting each message, so egress
    /// connections stay open long enough to overlap — exposing the aggregate connection cap
    /// (T037). `ms: 0` clears it. Maps to the sink's `POST /hold`.
    SinkHold { ms: u64 },
}

impl FailureInjection {
    /// A permanent (5xx) hard rejection at RCPT carrying an enhanced status in the reply text.
    /// kumod records this as a bounce, which iris ingests and auto-suppresses.
    pub fn permanent_bounce(recipient: impl Into<String>, enhanced: &str) -> Self {
        FailureInjection::SinkResponse {
            recipient: recipient.into(),
            stage: Stage::Rcpt,
            code: 550,
            message: format!("{enhanced} no such user"),
        }
    }

    /// A transient (4xx) failure that keeps the message queued for retry.
    pub fn transient(recipient: impl Into<String>) -> Self {
        FailureInjection::SinkResponse {
            recipient: recipient.into(),
            stage: Stage::Data,
            code: 451,
            message: "4.3.0 try again later".into(),
        }
    }

    /// Validate shape (data-model.md): a sink response needs a non-empty recipient and a
    /// three-digit SMTP code.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            FailureInjection::SinkResponse {
                recipient, code, ..
            } => {
                if recipient.is_empty() {
                    return Err("recipient must be non-empty".into());
                }
                if !(200..=599).contains(code) {
                    return Err(format!("not a three-digit SMTP code: {code}"));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The capability this injection requires, if any.
    pub fn required_capability(&self) -> Option<Capability> {
        match self {
            FailureInjection::PostgresDown => Some(Capability::FaultInjectHostDown),
            FailureInjection::ScannerDown | FailureInjection::ScannerVerdict { .. } => {
                Some(Capability::Rspamd)
            }
            FailureInjection::WebhookFailFirst { .. } => Some(Capability::WebhookReceiver),
            _ => None,
        }
    }
}

/// The provider contract (contracts/provider-contract.md). Synchronous surface; async
/// implementations block internally so trial functions stay sync.
pub trait EnvironmentProvider: Send + Sync {
    /// Capabilities this provider offers in its current topology.
    fn capabilities(&self) -> CapabilitySet;

    /// Bring the environment up and return its endpoints.
    fn up(&self) -> Result<Endpoints, ProviderError>;

    /// Tear the environment down (idempotent; also called on drop by the runner).
    fn down(&self) -> Result<(), ProviderError>;

    /// Apply the pending iris config and wait for kumod to reload.
    fn apply_and_reload(&self, node: usize) -> Result<(), ProviderError>;

    /// Restart the kumod process on a node (process bounce; connections drop).
    fn restart(&self, node: usize) -> Result<(), ProviderError>;

    /// Hot-reload kumod's policy in place without restarting the process (e.g. SIGHUP).
    /// Live connections must survive this (FR-018).
    fn reload(&self, node: usize) -> Result<(), ProviderError>;

    /// Inject a message via SMTP with extra RFC822 headers; returns a message id handle
    /// (the recipient, used to correlate with the sink's recorded messages).
    fn inject(
        &self,
        from: &str,
        to: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<String, ProviderError>;

    /// Inject a message via a SPECIFIC node's submission listener (multi-node stacks). The
    /// default ignores `node` and delegates to [`inject`] — single-node providers need no
    /// per-node routing; cluster providers override to pick that node's SMTP endpoint (T037).
    fn inject_at(
        &self,
        _node: usize,
        from: &str,
        to: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<String, ProviderError> {
        self.inject(from, to, headers, body)
    }

    /// Inject a failure condition.
    fn force_failure(&self, f: &FailureInjection) -> Result<(), ProviderError>;

    /// Reverse a previously-injected failure (restart a stopped service, reset the sink or the
    /// scanner verdict). Scenarios call this in teardown so the shared environment is left healthy.
    fn clear_failure(&self, f: &FailureInjection) -> Result<(), ProviderError>;

    /// Read an observation of the given kind. Returns `CapabilityAbsent` to request a skip.
    fn observe(&self, query: &ObserveQuery) -> Result<Observation, ProviderError>;

    /// Endpoints of the running environment (valid after `up`).
    fn endpoints(&self) -> Result<Endpoints, ProviderError>;

    /// GET an iris API path (relative to the node's API base) and parse JSON.
    fn iris_get(&self, node: usize, path: &str) -> Result<serde_json::Value, ProviderError>;

    /// POST JSON to an iris API path and parse the JSON reply.
    fn iris_post(
        &self,
        node: usize,
        path: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError>;

    /// DELETE an iris API path (used by scenario teardown to remove created resources).
    fn iris_delete(&self, node: usize, path: &str) -> Result<(), ProviderError>;

    /// PATCH JSON to an iris API path and parse the JSON reply (partial updates,
    /// e.g. toggling a listener's `require_auth`).
    fn iris_patch(
        &self,
        node: usize,
        path: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError>;

    /// Capture a diagnostic bundle (loaded policy + kumod log + metrics, secrets redacted)
    /// for a failed scenario, rendered as text (FR-031). The default is `None` — providers
    /// without a live environment (the stub) have nothing to capture; live providers override.
    fn capture_diagnostics(&self, _scenario_id: &str) -> Option<String> {
        None
    }

    /// Run a command inside a specific node's iris container and return its stdout. Used by
    /// cluster scenarios to check per-node materialized secret files. Default: unsupported.
    fn node_exec(&self, _node: usize, _argv: &[&str]) -> Result<String, ProviderError> {
        Err(ProviderError::Environment(
            "node_exec is not supported by this provider".to_string(),
        ))
    }
}

/// What to observe. Each maps to one `Observation` variant and one capability.
#[derive(Debug, Clone)]
pub enum ObserveQuery {
    Metric {
        name: String,
    },
    Log {
        pattern: String,
    },
    Maildir {
        message_id: String,
    },
    Webhook {
        message_id: String,
        secret: Option<String>,
    },
    ValkeyKey {
        key: String,
    },
    PostgresScalar {
        sql: String,
        column: String,
    },
    LoadedPolicyChecksum {
        node: usize,
    },
    Wire {
        message_id: String,
    },
    Message {
        message_id: String,
    },
    /// The delivery sink's high-water mark of simultaneously-open SMTP sessions (and total
    /// deliveries) since the last reset — the oracle for the cluster-shared connection cap
    /// (T037). Reads the sink's `/stats`.
    SinkConcurrency,
}

impl ObserveQuery {
    /// The capability this query requires.
    pub fn required_capability(&self) -> Capability {
        match self {
            ObserveQuery::Metric { .. } => Capability::MetricsRead,
            ObserveQuery::Log { .. } => Capability::LogRead,
            ObserveQuery::Maildir { .. } => Capability::MaildirRead,
            ObserveQuery::Webhook { .. } => Capability::WebhookReceiver,
            ObserveQuery::ValkeyKey { .. } => Capability::ValkeyRead,
            ObserveQuery::PostgresScalar { .. } => Capability::PostgresRead,
            ObserveQuery::LoadedPolicyChecksum { .. } => Capability::RealKumod,
            ObserveQuery::Wire { .. } => Capability::TlsInspect,
            ObserveQuery::Message { .. } => Capability::TlsInspect,
            ObserveQuery::SinkConcurrency => Capability::MetricsRead,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_set_satisfies_and_missing() {
        let have = CapabilitySet::new()
            .with(Capability::RealKumod)
            .with(Capability::MetricsRead);
        assert!(have.satisfies(&[Capability::RealKumod]));
        assert!(!have.satisfies(&[Capability::RealKumod, Capability::SocksProxy]));
        assert_eq!(
            have.missing(&[Capability::SocksProxy, Capability::RealKumod]),
            vec![Capability::SocksProxy]
        );
    }

    #[test]
    fn capability_set_dedups() {
        let s: CapabilitySet = [Capability::RealKumod, Capability::RealKumod]
            .into_iter()
            .collect();
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn failure_injection_validation() {
        assert!(FailureInjection::permanent_bounce("a@x", "5.1.1")
            .validate()
            .is_ok());
        assert!(FailureInjection::transient("a@x").validate().is_ok());
        // Empty recipient and out-of-range code are rejected.
        assert!(FailureInjection::SinkResponse {
            recipient: String::new(),
            stage: Stage::Data,
            code: 550,
            message: "x".into(),
        }
        .validate()
        .is_err());
        assert!(FailureInjection::SinkResponse {
            recipient: "a@x".into(),
            stage: Stage::Data,
            code: 999,
            message: "x".into(),
        }
        .validate()
        .is_err());
    }

    #[test]
    fn permanent_bounce_is_5xx_at_rcpt() {
        let FailureInjection::SinkResponse {
            stage,
            code,
            message,
            ..
        } = FailureInjection::permanent_bounce("a@x", "5.1.1")
        else {
            panic!("expected SinkResponse");
        };
        assert_eq!(stage, Stage::Rcpt);
        assert_eq!(code, 550);
        assert!(message.starts_with("5.1.1"));
    }

    #[test]
    fn failure_injection_required_capability() {
        assert_eq!(
            FailureInjection::PostgresDown.required_capability(),
            Some(Capability::FaultInjectHostDown)
        );
        assert_eq!(
            FailureInjection::transient("a@x").required_capability(),
            None
        );
    }

    #[test]
    fn observe_query_capability_mapping() {
        assert_eq!(
            ObserveQuery::Maildir {
                message_id: "x".into()
            }
            .required_capability(),
            Capability::MaildirRead
        );
        // The webhook and metric/log/valkey/postgres/wire/message queries map too.
        assert_eq!(
            ObserveQuery::Webhook {
                message_id: "x".into(),
                secret: None,
            }
            .required_capability(),
            Capability::WebhookReceiver
        );
        assert_eq!(
            ObserveQuery::Wire {
                message_id: "x".into()
            }
            .required_capability(),
            Capability::TlsInspect
        );
    }

    #[test]
    fn every_capability_token_is_unique_and_matches_display() {
        // All variants — keep in sync with the enum; the test fails to compile if one is dropped.
        let all = [
            Capability::RealKumod,
            Capability::MultiNode,
            Capability::SocksProxy,
            Capability::Rspamd,
            Capability::MaildirRead,
            Capability::WebhookReceiver,
            Capability::ValkeyRead,
            Capability::PostgresRead,
            Capability::MetricsRead,
            Capability::LogRead,
            Capability::DnsControl,
            Capability::FaultInjectHostDown,
            Capability::TlsInspect,
            Capability::VerpEnabled,
            Capability::DkimSigner,
            Capability::ScanEnrichment,
            Capability::FailOpenScan,
            Capability::SmtpAuth,
            Capability::Injection,
        ];
        let mut seen = std::collections::BTreeSet::new();
        for cap in all {
            let t = cap.token();
            assert!(!t.is_empty(), "{cap:?} has an empty token");
            assert_eq!(t, cap.to_string(), "Display must equal token for {cap:?}");
            assert!(seen.insert(t), "duplicate token {t}");
        }
        assert_eq!(seen.len(), all.len());
    }

    #[test]
    fn webhook_fail_first_requires_receiver_and_validates() {
        let f = FailureInjection::WebhookFailFirst { count: 1 };
        assert_eq!(f.required_capability(), Some(Capability::WebhookReceiver));
        assert!(f.validate().is_ok());
        assert!(FailureInjection::WebhookFailFirst { count: 0 }
            .validate()
            .is_ok());
    }

    #[test]
    fn stage_tokens() {
        assert_eq!(Stage::Rcpt.token(), "rcpt");
        assert_eq!(Stage::Data.token(), "data");
    }
}
