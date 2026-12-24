//! I/O-boundary traits. Keeping DNS and TLS behind traits lets the pure check logic in `dns.rs`
//! and `tls.rs` be unit-tested with deterministic fakes — no network. Live implementations are in
//! `live.rs`. See specs/006-tools-self-test/data-model.md.

use std::net::IpAddr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};

/// A probe error — any failure (timeout surfaced by the engine, resolver error, unreachable host).
/// Carries a short message used as the `observed`/`hint` context and maps to `unknown`.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct ProbeError(pub String);

impl ProbeError {
    pub fn new(msg: impl Into<String>) -> Self {
        ProbeError(msg.into())
    }
}

pub type ProbeResult<T> = Result<T, ProbeError>;

/// DNS lookups needed by the DNS/SPF/DKIM checks.
#[async_trait]
pub trait DnsProbe: Send + Sync {
    /// Forward A/AAAA resolution of a hostname.
    async fn lookup_ip(&self, host: &str) -> ProbeResult<Vec<IpAddr>>;
    /// Reverse (PTR) lookup of an IP → the PTR hostnames.
    async fn reverse(&self, ip: IpAddr) -> ProbeResult<Vec<String>>;
    /// MX exchange hosts for a domain.
    async fn mx(&self, domain: &str) -> ProbeResult<Vec<String>>;
    /// Raw TXT strings at a name (used for SPF at the domain and DKIM at selector._domainkey).
    async fn txt(&self, name: &str) -> ProbeResult<Vec<String>>;
}

/// The outcome of inspecting one TLS endpoint or certificate file. Never carries private key bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsInspection {
    /// Whether the presented chain validates against the trust roots.
    pub chain_trusted: bool,
    /// Leaf certificate expiry (`notAfter`), if parsed.
    pub not_after: Option<DateTime<Utc>>,
    /// Whether the certificate matches the expected hostname (None if not evaluated).
    pub hostname_matches: Option<bool>,
    /// Issuer DN, for diagnosing untrusted/internal-CA chains.
    pub issuer: Option<String>,
    /// A transport/parse error that prevented inspection (maps the check to `unknown`).
    pub error: Option<String>,
}

/// TLS certificate inspection needed by the TLS checks.
#[async_trait]
pub trait TlsProbe: Send + Sync {
    /// Probe a live endpoint (`hostname`) by connecting to `target` (host[:port] or domain).
    async fn inspect_endpoint(&self, hostname: &str, target: &str) -> TlsInspection;
    /// Inspect an on-disk certificate file, checking it against `hostname`.
    async fn inspect_cert_file(&self, path: &str, hostname: &str) -> TlsInspection;
}
