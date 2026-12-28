//! Concurrent orchestration: fan every target's checks out under a per-check timeout and a
//! concurrency bound, guarantee every target yields results (isolation), group by category, and
//! roll up the verdict. See specs/006-tools-self-test/data-model.md and research.md §5.

use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use futures::stream::{FuturesUnordered, StreamExt};

use crate::probe::{DnsProbe, TlsProbe};
use crate::report::{verdict_of, CheckCategory, CheckGroup, CheckResult, Counts, SelfTestReport};
use crate::target::{CheckTarget, SelfTestOptions};
use crate::{dns, tls};

const CATEGORIES: [CheckCategory; 7] = [
    CheckCategory::Services,
    CheckCategory::Dns,
    CheckCategory::Dkim,
    CheckCategory::Spf,
    CheckCategory::Dmarc,
    CheckCategory::Tls,
    CheckCategory::Routing,
];

/// Run every check for `targets` concurrently and assemble the report.
pub async fn run(
    targets: Vec<CheckTarget>,
    opts: SelfTestOptions,
    dns_probe: Arc<dyn DnsProbe>,
    tls_probe: Arc<dyn TlsProbe>,
) -> SelfTestReport {
    let started = Instant::now();
    let semaphore = Arc::new(tokio::sync::Semaphore::new(opts.max_concurrency.max(1)));

    let mut futs = FuturesUnordered::new();
    for target in targets {
        let dns_probe = dns_probe.clone();
        let tls_probe = tls_probe.clone();
        let sem = semaphore.clone();
        futs.push(async move {
            // Bound concurrency; permit released when this task completes.
            let _permit = sem.acquire_owned().await.expect("semaphore not closed");
            run_target(&target, &opts, dns_probe.as_ref(), tls_probe.as_ref()).await
        });
    }

    let mut all: Vec<CheckResult> = Vec::new();
    while let Some(mut batch) = futs.next().await {
        all.append(&mut batch);
    }

    // Group by category, with an explicit "nothing to check" for empty categories (FR-017).
    let groups = CATEGORIES
        .iter()
        .map(|cat| {
            let results: Vec<CheckResult> =
                all.iter().filter(|r| r.category == *cat).cloned().collect();
            let empty_reason = results.is_empty().then(|| "nothing to check".to_string());
            CheckGroup {
                category: *cat,
                results,
                empty_reason,
            }
        })
        .collect();

    SelfTestReport {
        verdict: verdict_of(all.iter()),
        generated_at: Utc::now(),
        duration_ms: started.elapsed().as_millis() as u64,
        counts: Counts::tally(&all),
        groups,
    }
}

/// Run one target's checks, each bounded by the per-check timeout. A timeout maps every check the
/// target would have produced to `unknown` — the target still yields results, never aborting the run.
async fn run_target(
    target: &CheckTarget,
    opts: &SelfTestOptions,
    dns_probe: &dyn DnsProbe,
    tls_probe: &dyn TlsProbe,
) -> Vec<CheckResult> {
    let fut = produce(target, opts, dns_probe, tls_probe);
    match tokio::time::timeout(opts.per_check_timeout, fut).await {
        Ok(results) => results,
        Err(_) => vec![timeout_result(target)],
    }
}

async fn produce(
    target: &CheckTarget,
    opts: &SelfTestOptions,
    dns_probe: &dyn DnsProbe,
    tls_probe: &dyn TlsProbe,
) -> Vec<CheckResult> {
    match target {
        CheckTarget::Known(result) => vec![result.clone()],
        CheckTarget::Vmta {
            ehlo_hostname,
            egress_ip,
        } => dns::check_vmta(dns_probe, ehlo_hostname, egress_ip).await,
        CheckTarget::DkimDomain {
            domain,
            selector,
            configured_public_key,
        } => dns::check_dkim(dns_probe, domain, selector, configured_public_key).await,
        CheckTarget::SendingDomain { domain, egress_ips } => {
            dns::check_spf(dns_probe, domain, egress_ips).await
        }
        CheckTarget::BounceDomain { domain, egress_ips } => {
            dns::check_bounce_domain(dns_probe, domain, egress_ips).await
        }
        CheckTarget::Dmarc { domain } => dns::check_dmarc(dns_probe, domain).await,
        CheckTarget::TlsEndpoint {
            kind,
            hostname,
            cert_path,
            target_domain,
        } => {
            tls::check_tls(
                tls_probe,
                kind,
                hostname,
                cert_path.as_deref(),
                target_domain.as_deref(),
                opts.near_expiry,
            )
            .await
        }
    }
}

/// The single `unknown` result produced when a target's whole check batch times out.
fn timeout_result(target: &CheckTarget) -> CheckResult {
    let (cat, label, name) = match target {
        CheckTarget::Known(result) => return result.clone(),
        CheckTarget::Vmta { ehlo_hostname, .. } => {
            (CheckCategory::Dns, ehlo_hostname.clone(), "ehlo_a")
        }
        CheckTarget::DkimDomain {
            domain, selector, ..
        } => (
            CheckCategory::Dkim,
            format!("{selector}._domainkey.{domain}"),
            "dkim_txt",
        ),
        CheckTarget::SendingDomain { domain, .. } => {
            (CheckCategory::Spf, domain.clone(), "spf_present")
        }
        CheckTarget::BounceDomain { domain, .. } => {
            (CheckCategory::Dns, domain.clone(), "bounce_mx")
        }
        CheckTarget::Dmarc { domain } => (CheckCategory::Dmarc, domain.clone(), "dmarc_present"),
        CheckTarget::TlsEndpoint { hostname, .. } => {
            (CheckCategory::Tls, hostname.clone(), "tls_chain")
        }
    };
    CheckResult::unknown(
        cat,
        label,
        name,
        Some("check timed out".into()),
        "The check did not complete within the time limit; the target may be slow or unreachable.",
    )
}

/// Determine which categories a target set contributes to (used by the empty-category
/// logic and by callers that want to preview coverage). Exposed for tests.
pub fn categories_present(targets: &[CheckTarget]) -> Vec<CheckCategory> {
    let mut present = Vec::new();
    for t in targets {
        let c = match t {
            CheckTarget::Known(result) => result.category,
            CheckTarget::Vmta { .. } | CheckTarget::BounceDomain { .. } => CheckCategory::Dns,
            CheckTarget::DkimDomain { .. } => CheckCategory::Dkim,
            CheckTarget::SendingDomain { .. } => CheckCategory::Spf,
            CheckTarget::Dmarc { .. } => CheckCategory::Dmarc,
            CheckTarget::TlsEndpoint { .. } => CheckCategory::Tls,
        };
        if !present.contains(&c) {
            present.push(c);
        }
    }
    present
}
