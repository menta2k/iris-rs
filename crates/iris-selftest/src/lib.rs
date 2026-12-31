//! iris-selftest: the system health "doctor" check engine.
//!
//! Enumerated [`CheckTarget`]s (built by the API handler from the active configuration) are run
//! concurrently by [`engine::run`] behind the [`DnsProbe`] / [`TlsProbe`] I/O-boundary traits,
//! producing a [`SelfTestReport`]. The pure check logic (`dns`, `dkim`, `tls`) is unit-tested with
//! fake probes — no network. Live probes are in [`live`].
//!
//! See specs/006-tools-self-test/ for the spec, data model, and contract.

pub mod blocklist;
pub mod dkim;
pub mod dns;
pub mod engine;
pub mod live;
pub mod lmtp;
pub mod probe;
pub mod proxy;
pub mod report;
pub mod spf;
pub mod target;
pub mod tls;

pub use engine::run;
pub use probe::{DnsProbe, ProbeError, ProbeResult, TlsInspection, TlsProbe};
pub use report::{
    verdict_of, AggregateVerdict, CheckCategory, CheckGroup, CheckResult, CheckStatus, Counts,
    SelfTestReport,
};
pub use target::{CheckTarget, SelfTestOptions, TlsEndpointKind};
