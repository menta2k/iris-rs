//! DNS / DKIM / SPF checks, pure over the `DnsProbe` trait.
//!
//! Each function returns a vec of `CheckResult`s and never panics: a probe error maps to `unknown`,
//! a missing record maps to `fail`/`warn` per the check. See specs/006-tools-self-test/data-model.md.

use std::collections::BTreeSet;
use std::net::IpAddr;

use iris_core::ip_health::{DnsStatus, ReverseDns};

use crate::dkim;
use crate::probe::DnsProbe;
use crate::report::{CheckCategory, CheckResult, CheckStatus};
use crate::spf::{is_public, spf_records, Evaluator, SpfVerdict};

const DNS: CheckCategory = CheckCategory::Dns;
const DKIM: CheckCategory = CheckCategory::Dkim;
const SPF: CheckCategory = CheckCategory::Spf;

/// VMTA DNS checks: EHLO A/AAAA, egress PTR, forward-confirmed reverse DNS, MX of the EHLO host.
pub async fn check_vmta(
    dns: &dyn DnsProbe,
    ehlo_hostname: &str,
    egress_ip: &str,
) -> Vec<CheckResult> {
    let label = ehlo_hostname.to_string();
    let mut out = Vec::new();

    // ehlo_a: the EHLO hostname resolves to at least one address.
    match dns.lookup_ip(ehlo_hostname).await {
        Ok(ips) if !ips.is_empty() => {
            let obs = ips
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            out.push(CheckResult::pass(DNS, &label, "ehlo_a", Some(obs)));
        }
        Ok(_) => out.push(CheckResult::fail(
            DNS,
            &label,
            "ehlo_a",
            Some("no A/AAAA records".into()),
            "Publish an A/AAAA record for the EHLO hostname so receivers can resolve it.",
        )),
        Err(e) => out.push(CheckResult::unknown(
            DNS,
            &label,
            "ehlo_a",
            Some(e.0.clone()),
            "Could not resolve the EHLO hostname (DNS error/timeout); retry or check the resolver.",
        )),
    }

    // egress_ptr + ptr_fcrdns
    match egress_ip.parse::<IpAddr>() {
        Err(_) => out.push(CheckResult::unknown(
            DNS,
            &label,
            "egress_ptr",
            Some(format!("unparseable egress IP {egress_ip:?}")),
            "The VMTA's egress IP is not a valid IP address; fix the VMTA configuration.",
        )),
        Ok(ip) => match dns.reverse(ip).await {
            Err(e) => out.push(CheckResult::unknown(
                DNS,
                &label,
                "egress_ptr",
                Some(e.0.clone()),
                "Reverse DNS lookup failed (error/timeout); retry or check the resolver.",
            )),
            Ok(ptrs) if ptrs.is_empty() => out.push(CheckResult::fail(
                DNS,
                &label,
                "egress_ptr",
                Some(format!("no PTR for {ip}")),
                "Publish a PTR (reverse DNS) record for the egress IP — many receivers require it.",
            )),
            Ok(ptrs) => {
                let joined = ptrs.join(", ");
                out.push(CheckResult::pass(
                    DNS,
                    &label,
                    "egress_ptr",
                    Some(joined.clone()),
                ));
                // FCrDNS: at least one PTR name forward-resolves back to the egress IP.
                let mut confirmed = false;
                for name in &ptrs {
                    if let Ok(ips) = dns.lookup_ip(name.trim_end_matches('.')).await {
                        if ips.contains(&ip) {
                            confirmed = true;
                            break;
                        }
                    }
                }
                if confirmed {
                    out.push(CheckResult::pass(
                        DNS,
                        &label,
                        "ptr_fcrdns",
                        Some(format!("{joined} → {ip}")),
                    ));
                } else {
                    out.push(CheckResult::warn(
                        DNS, &label, "ptr_fcrdns", Some(format!("{joined} does not resolve to {ip}")),
                        "Forward-confirmed reverse DNS fails: make the PTR name resolve back to the egress IP.",
                    ));
                }
            }
        },
    }

    // mx of the EHLO host (requested explicitly; EHLO hosts often legitimately lack MX → warn).
    match dns.mx(ehlo_hostname).await {
        Ok(hosts) if !hosts.is_empty() => {
            out.push(CheckResult::pass(DNS, &label, "mx", Some(hosts.join(", "))))
        }
        Ok(_) => out.push(CheckResult::warn(
            DNS, &label, "mx", Some("no MX records".into()),
            "No MX for the EHLO hostname. Usually fine for a send-only identity; add one only if it also receives mail.",
        )),
        Err(e) => out.push(CheckResult::unknown(
            DNS, &label, "mx", Some(e.0.clone()),
            "MX lookup failed (error/timeout); retry or check the resolver.",
        )),
    }

    out
}

/// The name of `ip`, and whether it leads back to it. Many receivers refuse mail otherwise.
pub async fn reverse_dns(dns: &dyn DnsProbe, ip: IpAddr) -> ReverseDns {
    let result = |status, name: Option<&String>, detail: String| ReverseDns {
        status,
        name: name.map(|n| n.trim_end_matches('.').to_string()),
        detail,
    };
    let names = match dns.reverse(ip).await {
        Ok(names) => names,
        Err(_) => return result(DnsStatus::Unknown, None, "DNS did not answer.".into()),
    };
    let Some(first) = names.first() else {
        let detail = format!("{ip} has no name in DNS (PTR record).");
        return result(DnsStatus::Wrong, None, detail);
    };
    let mut unanswered = false;
    for name in &names {
        match dns.lookup_ip(name.trim_end_matches('.')).await {
            Ok(ips) if ips.contains(&ip) => {
                return result(
                    DnsStatus::Ok,
                    Some(name),
                    "The name leads back to it.".into(),
                );
            }
            Ok(_) => {}
            Err(_) => unanswered = true,
        }
    }
    if unanswered {
        return result(
            DnsStatus::Unknown,
            Some(first),
            "DNS did not answer.".into(),
        );
    }
    let detail = format!(
        "Its name {} does not lead back to {ip}.",
        first.trim_end_matches('.')
    );
    result(DnsStatus::Wrong, Some(first), detail)
}

/// DKIM check: the `selector._domainkey.domain` TXT publishes a v=DKIM1 record whose key matches
/// iris's configured public key for the selector.
pub async fn check_dkim(
    dns: &dyn DnsProbe,
    domain: &str,
    selector: &str,
    configured_public_key: &str,
) -> Vec<CheckResult> {
    let name = format!("{selector}._domainkey.{domain}");
    let label = name.clone();
    match dns.txt(&name).await {
        Err(e) => vec![CheckResult::unknown(
            DKIM,
            &label,
            "dkim_txt",
            Some(e.0),
            "DKIM TXT lookup failed (error/timeout); retry or check the resolver.",
        )],
        Ok(txts) => {
            let dkim_txt = txts.iter().find(|t| dkim::is_dkim_record(t));
            match dkim_txt {
                None => {
                    vec![CheckResult::fail(
                    DKIM, &label, "dkim_txt", Some("no DKIM TXT record".into()),
                    "Publish the DKIM TXT record shown on the DKIM Domains page at this selector.",
                )]
                }
                Some(txt) => {
                    let mut out = vec![CheckResult::pass(
                        DKIM,
                        &label,
                        "dkim_txt",
                        Some("DKIM record present".into()),
                    )];
                    match dkim::published_key(txt) {
                        None => out.push(CheckResult::fail(
                            DKIM, &label, "dkim_key_match", Some("record has no/empty p= key".into()),
                            "The published DKIM record has no public key (p=); re-publish the selector's key.",
                        )),
                        Some(p) if dkim::keys_match(&p, configured_public_key) => out.push(
                            CheckResult::pass(DKIM, &label, "dkim_key_match", Some("published key matches configured key".into())),
                        ),
                        Some(_) => out.push(CheckResult::fail(
                            DKIM, &label, "dkim_key_match", Some("published key ≠ configured key".into()),
                            "The published DKIM key differs from iris's key (stale/rotated selector); re-publish the current key.",
                        )),
                    }
                    out
                }
            }
        }
    }
}

/// SPF of a sending domain: exactly one record, and it allows all egress IPs.
pub async fn check_spf(
    dns: &dyn DnsProbe,
    domain: &str,
    egress_ips: &[String],
) -> Vec<CheckResult> {
    let label = domain.to_string();
    let txts = match dns.txt(domain).await {
        Ok(txts) => txts,
        Err(e) => {
            return vec![CheckResult::unknown(
                SPF,
                &label,
                "spf_present",
                Some(e.0),
                "SPF TXT lookup failed (error/timeout); retry or check the resolver.",
            )]
        }
    };
    let spf = spf_records(&txts);
    let Some(record) = spf.first() else {
        return vec![CheckResult::fail(
            SPF,
            &label,
            "spf_present",
            Some("no v=spf1 TXT record".into()),
            "Publish an SPF (v=spf1) TXT record authorizing your sending sources.",
        )];
    };
    let mut out = vec![CheckResult::pass(
        SPF,
        &label,
        "spf_present",
        Some(record.clone()),
    )];
    if spf.len() > 1 {
        out.push(CheckResult::fail(
            SPF,
            &label,
            "spf_multi",
            Some(format!("{} v=spf1 records", spf.len())),
            "Multiple SPF records are RFC-invalid; merge them into exactly one v=spf1 record.",
        ));
        return out;
    }
    let ips: BTreeSet<IpAddr> = egress_ips
        .iter()
        .filter_map(|ip| ip.parse().ok())
        .filter(|ip| is_public(*ip))
        .collect();
    if !ips.is_empty() {
        out.push(authorizes(dns, domain, &ips).await);
    }
    out
}

/// Whether the domain's only SPF record allows all of `ips`.
async fn authorizes(dns: &dyn DnsProbe, domain: &str, ips: &BTreeSet<IpAddr>) -> CheckResult {
    const NAME: &str = "spf_authorizes_ip";
    let mut evaluator = Evaluator::new(dns);
    let (mut refused, mut unsure) = (vec![], None);
    for ip in ips {
        match evaluator.verdict(domain, *ip).await {
            SpfVerdict::Authorized => {}
            SpfVerdict::NotAuthorized => refused.push(ip.to_string()),
            SpfVerdict::Unsure(why) => unsure = Some(why),
            SpfVerdict::Invalid(why) => {
                return CheckResult::fail(
                    SPF,
                    domain,
                    NAME,
                    Some(format!("the record is not valid: {why}")),
                    "Correct the SPF record; receivers do not accept it as it is.",
                )
            }
        }
    }
    if !refused.is_empty() {
        return CheckResult::warn(
            SPF,
            domain,
            NAME,
            Some(format!("not allowed: {}", refused.join(", "))),
            "Add these egress IPs to the SPF record if they send mail for this domain.",
        );
    }
    if let Some(why) = unsure {
        return CheckResult::unknown(
            SPF,
            domain,
            NAME,
            Some(why),
            "Iris could not evaluate the whole SPF record.",
        );
    }
    CheckResult::pass(SPF, domain, NAME, Some("all egress IPs are allowed".into()))
}

/// A domain that bounces come back to: its mail must arrive here, and receivers look for the
/// SPF record of the return address there.
pub async fn check_bounce_domain(
    dns: &dyn DnsProbe,
    domain: &str,
    egress_ips: &[String],
) -> Vec<CheckResult> {
    let mut out = vec![check_bounce_mx(dns, domain, egress_ips).await];
    out.extend(check_spf(dns, domain, egress_ips).await);
    out
}

async fn check_bounce_mx(dns: &dyn DnsProbe, domain: &str, egress_ips: &[String]) -> CheckResult {
    const NAME: &str = "bounce_mx";
    let hosts = match dns.mx(domain).await {
        Ok(hosts) => hosts,
        Err(e) => {
            let hint = "MX lookup failed (error/timeout); retry or check the resolver.";
            return CheckResult::unknown(DNS, domain, NAME, Some(e.0), hint);
        }
    };
    if hosts.iter().all(|h| h == ".") {
        return CheckResult::fail(
            DNS,
            domain,
            NAME,
            Some("no MX record".into()),
            "Bounces cannot come back. Publish the MX records listed under Operations, Global Settings.",
        );
    }
    let own: BTreeSet<IpAddr> = egress_ips.iter().filter_map(|ip| ip.parse().ok()).collect();
    let (mut elsewhere, mut unresolved) = (vec![], vec![]);
    for host in &hosts {
        match dns.lookup_ip(host.trim_end_matches('.')).await {
            Ok(ips) if ips.iter().any(|ip| own.contains(ip)) => {}
            Ok(ips) if !ips.is_empty() => {
                let ips: Vec<String> = ips.iter().map(ToString::to_string).collect();
                elsewhere.push(format!("{host} ({})", ips.join(", ")));
            }
            Ok(_) | Err(_) => unresolved.push(host.clone()),
        }
    }
    if !elsewhere.is_empty() {
        return CheckResult::warn(
            DNS,
            domain,
            NAME,
            Some(format!("leads to {}", elsewhere.join(", "))),
            "This is not the address of a VMTA. If it is another server, bounces are lost: let the MX lead to the nodes. If the nodes take mail at other addresses, this is right.",
        );
    }
    if !unresolved.is_empty() {
        return CheckResult::warn(
            DNS,
            domain,
            NAME,
            Some(format!("without an address: {}", unresolved.join(", "))),
            "Bounces cannot be delivered to these hosts. Give them an A record or remove them from the MX.",
        );
    }
    CheckResult::pass(DNS, domain, NAME, Some(hosts.join(", ")))
}

/// MX of a sending domain: replies and bounces need it, and some receivers check it.
pub async fn check_domain_mx(dns: &dyn DnsProbe, domain: &str) -> CheckResult {
    match dns.mx(domain).await {
        Ok(hosts) if hosts.iter().any(|h| h != ".") => {
            CheckResult::pass(DNS, domain, "domain_mx", Some(hosts.join(", ")))
        }
        Ok(_) => CheckResult::warn(
            DNS,
            domain,
            "domain_mx",
            Some("no MX record".into()),
            "Publish an MX record: without one, replies may not arrive, and some receivers refuse the domain.",
        ),
        Err(e) => CheckResult::unknown(
            DNS,
            domain,
            "domain_mx",
            Some(e.0),
            "MX lookup failed (error/timeout); retry or check the resolver.",
        ),
    }
}

/// DMARC of a sending domain, or else of its organisation, as RFC 7489 looks it up.
pub async fn check_dmarc(dns: &dyn DnsProbe, domain: &str) -> Vec<CheckResult> {
    let result = |status, detail: String, hint: &str| {
        vec![CheckResult::non_pass(
            CheckCategory::Dmarc,
            domain,
            "dmarc_present",
            status,
            Some(detail),
            hint,
        )]
    };
    let domain = domain.trim_end_matches('.');
    let organisation = psl::domain_str(domain).filter(|o| *o != domain);
    for at in std::iter::once(domain).chain(organisation) {
        let name = format!("_dmarc.{at}");
        let txts = match dns.txt(&name).await {
            Ok(txts) => txts,
            Err(e) => {
                let hint = "DMARC TXT lookup failed (error/timeout); retry or check the resolver.";
                return result(CheckStatus::Unknown, e.0, hint);
            }
        };
        let is_dmarc = |t: &&String| tag(t, "v").is_some_and(|v| v == "DMARC1");
        let records: Vec<_> = txts.iter().filter(is_dmarc).collect();
        match records[..] {
            [] => {}
            [record] => {
                let inherited = at != domain;
                let policy = tag(record, "sp")
                    .filter(|_| inherited)
                    .or_else(|| tag(record, "p"))
                    .map(|p| p.to_ascii_lowercase());
                if !matches!(policy.as_deref(), Some("none" | "quarantine" | "reject")) {
                    let hint = "Set p= to none, quarantine or reject; receivers ignore the record as it is.";
                    let detail = format!("{name} has no valid policy: {record}");
                    return result(CheckStatus::Fail, detail, hint);
                }
                return vec![CheckResult::pass(
                    CheckCategory::Dmarc,
                    domain,
                    "dmarc_present",
                    Some(format!("{name}: {record}")),
                )];
            }
            _ => {
                let detail = format!("{} records at {name}", records.len());
                let hint = "Keep exactly one DMARC record; receivers ignore all of them.";
                return result(CheckStatus::Fail, detail, hint);
            }
        }
    }
    let detail = "no DMARC record".to_string();
    let hint = "Publish a DMARC record; large receivers require one. Start with p=none to only get reports.";
    result(CheckStatus::Warn, detail, hint)
}

/// The value of `name=` in a record such as `v=DMARC1; p=none`.
fn tag<'a>(record: &'a str, name: &str) -> Option<&'a str> {
    record.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}
