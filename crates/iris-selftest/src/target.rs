//! Check inputs (built by the API handler from the active config) and run options.
//! See specs/006-tools-self-test/data-model.md.

use std::time::Duration;

use crate::report::CheckResult;

/// What kind of TLS endpoint a `CheckTarget::TlsEndpoint` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TlsEndpointKind {
    /// A listener's on-disk certificate (validated from `cert_path`, no live handshake).
    ListenerCert,
    /// A per-domain egress TLS policy requiring TLS (probe the destination domain).
    EgressRequire,
}

/// A configured item to check. Produced from repositories; the engine never touches the DB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckTarget {
    /// Checked elsewhere, for example by the nodes themselves.
    Known(CheckResult),
    /// A VMTA: EHLO identity + egress IP (DNS category — A/AAAA, PTR, FCrDNS, MX).
    Vmta {
        ehlo_hostname: String,
        egress_ip: String,
    },
    /// An enabled DKIM signer (DKIM category — selector._domainkey TXT + key match).
    DkimDomain {
        domain: String,
        selector: String,
        configured_public_key: String,
    },
    /// A sending domain (SPF category — one v=spf1 record that allows the egress IPs).
    SendingDomain {
        domain: String,
        egress_ips: Vec<String>,
    },
    /// A domain that bounces come back to (DNS and SPF).
    BounceDomain {
        domain: String,
        egress_ips: Vec<String>,
    },
    /// A sending domain (DMARC category — the policy receivers apply).
    Dmarc { domain: String },
    /// A TLS endpoint (TLS category — chain/expiry/hostname).
    TlsEndpoint {
        kind: TlsEndpointKind,
        hostname: String,
        /// Set for `ListenerCert`: the on-disk certificate path.
        cert_path: Option<String>,
        /// Set for `EgressRequire`: the destination domain to probe.
        target_domain: Option<String>,
    },
}

/// Engine knobs. Defaults are implementation choices (not operator-configurable in v1).
#[derive(Debug, Clone, Copy)]
pub struct SelfTestOptions {
    /// Per-check timeout: every DNS query / TLS handshake is bounded by this.
    pub per_check_timeout: Duration,
    /// A certificate expiring within this window is a `warn`; already expired is a `fail`.
    pub near_expiry: Duration,
    /// Upper bound on concurrently in-flight checks.
    pub max_concurrency: usize,
}

impl Default for SelfTestOptions {
    fn default() -> Self {
        Self {
            per_check_timeout: Duration::from_secs(5),
            near_expiry: Duration::from_secs(30 * 24 * 60 * 60),
            max_concurrency: 16,
        }
    }
}
