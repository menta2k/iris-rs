//! TLS certificate checks, pure over the `TlsProbe` trait: chain trust, expiry (warn near,
//! fail expired), hostname match. See specs/006-tools-self-test/data-model.md.

use std::time::Duration;

use chrono::Utc;

use crate::probe::{TlsInspection, TlsProbe};
use crate::report::{CheckCategory, CheckResult};
use crate::target::TlsEndpointKind;

const TLS: CheckCategory = CheckCategory::Tls;

/// Turn one `TlsInspection` into the chain/expiry/hostname check results for an endpoint.
pub async fn check_tls(
    tls: &dyn TlsProbe,
    kind: &TlsEndpointKind,
    hostname: &str,
    cert_path: Option<&str>,
    target_domain: Option<&str>,
    near_expiry: Duration,
) -> Vec<CheckResult> {
    let label = hostname.to_string();
    let inspection = match kind {
        TlsEndpointKind::ListenerCert => {
            let path = cert_path.unwrap_or("");
            tls.inspect_cert_file(path, hostname).await
        }
        TlsEndpointKind::EgressRequire => {
            let target = target_domain.unwrap_or(hostname);
            tls.inspect_endpoint(hostname, target).await
        }
    };
    results_from(&label, &inspection, near_expiry)
}

/// Map a `TlsInspection` into the tls_chain / tls_expiry / tls_hostname results.
pub fn results_from(label: &str, insp: &TlsInspection, near_expiry: Duration) -> Vec<CheckResult> {
    // A transport/parse error means we could not inspect: one unknown, nothing else to assert.
    if let Some(err) = &insp.error {
        return vec![CheckResult::unknown(
            TLS, label, "tls_chain", Some(err.clone()),
            "Could not establish/inspect TLS (connection or parse error/timeout); retry or check reachability.",
        )];
    }

    let mut out = Vec::new();

    // tls_chain
    if insp.chain_trusted {
        out.push(CheckResult::pass(
            TLS,
            label,
            "tls_chain",
            Some("chain validates against trust roots".into()),
        ));
    } else {
        let obs = insp
            .issuer
            .as_ref()
            .map(|i| format!("untrusted chain; issuer {i}"))
            .unwrap_or_else(|| "untrusted certificate chain".into());
        out.push(CheckResult::fail(
            TLS, label, "tls_chain", Some(obs),
            "The certificate chain is not trusted (self-signed or missing intermediates); install a publicly-trusted certificate and full chain.",
        ));
    }

    // tls_expiry
    match insp.not_after {
        None => out.push(CheckResult::unknown(
            TLS,
            label,
            "tls_expiry",
            Some("expiry not available".into()),
            "Could not read the certificate's expiry; verify the certificate is parseable.",
        )),
        Some(not_after) => {
            let now = Utc::now();
            if not_after <= now {
                out.push(CheckResult::fail(
                    TLS,
                    label,
                    "tls_expiry",
                    Some(format!("expired {not_after}")),
                    "The certificate has expired; renew it immediately.",
                ));
            } else {
                let remaining = not_after - now;
                let near =
                    chrono::Duration::from_std(near_expiry).unwrap_or(chrono::Duration::days(30));
                if remaining <= near {
                    out.push(CheckResult::warn(
                        TLS,
                        label,
                        "tls_expiry",
                        Some(format!(
                            "expires {not_after} ({} days)",
                            remaining.num_days()
                        )),
                        "The certificate is near expiry; renew it soon to avoid an outage.",
                    ));
                } else {
                    out.push(CheckResult::pass(
                        TLS,
                        label,
                        "tls_expiry",
                        Some(format!("valid until {not_after}")),
                    ));
                }
            }
        }
    }

    // tls_hostname
    match insp.hostname_matches {
        Some(true) => out.push(CheckResult::pass(TLS, label, "tls_hostname", Some(format!("matches {label}")))),
        Some(false) => out.push(CheckResult::fail(
            TLS, label, "tls_hostname", Some(format!("certificate does not match {label}")),
            "The certificate's names do not include this hostname; issue a certificate covering it.",
        )),
        None => { /* not evaluated for this endpoint kind */ }
    }

    out
}
