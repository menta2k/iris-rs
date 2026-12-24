//! DNS / DKIM / SPF checks, pure over the `DnsProbe` trait.
//!
//! Each function returns a vec of `CheckResult`s and never panics: a probe error maps to `unknown`,
//! a missing record maps to `fail`/`warn` per the check. See specs/006-tools-self-test/data-model.md.

use std::net::IpAddr;

use crate::dkim;
use crate::probe::DnsProbe;
use crate::report::{CheckCategory, CheckResult};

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
            let dkim_txt = txts.iter().find(|t| dkim::is_dkim1(t));
            match dkim_txt {
                None => {
                    vec![CheckResult::fail(
                    DKIM, &label, "dkim_txt", Some("no v=DKIM1 TXT record".into()),
                    "Publish the DKIM TXT record shown on the DKIM Domains page at this selector.",
                )]
                }
                Some(txt) => {
                    let mut out = vec![CheckResult::pass(
                        DKIM,
                        &label,
                        "dkim_txt",
                        Some("v=DKIM1 present".into()),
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

/// SPF check for a sending domain: v=spf1 presence, multi-record (RFC-invalid), and a best-effort
/// scan for the configured egress IPs among ip4:/ip6: mechanisms.
pub async fn check_spf(
    dns: &dyn DnsProbe,
    domain: &str,
    egress_ips: &[String],
) -> Vec<CheckResult> {
    let label = domain.to_string();
    match dns.txt(domain).await {
        Err(e) => vec![CheckResult::unknown(
            SPF,
            &label,
            "spf_present",
            Some(e.0),
            "SPF TXT lookup failed (error/timeout); retry or check the resolver.",
        )],
        Ok(txts) => {
            let spf: Vec<&String> = txts
                .iter()
                .filter(|t| t.trim_start().to_ascii_lowercase().starts_with("v=spf1"))
                .collect();
            if spf.is_empty() {
                return vec![CheckResult::fail(
                    SPF,
                    &label,
                    "spf_present",
                    Some("no v=spf1 TXT record".into()),
                    "Publish an SPF (v=spf1) TXT record authorizing your sending sources.",
                )];
            }
            let mut out = vec![CheckResult::pass(
                SPF,
                &label,
                "spf_present",
                Some(spf[0].clone()),
            )];
            if spf.len() > 1 {
                out.push(CheckResult::fail(
                    SPF, &label, "spf_multi", Some(format!("{} v=spf1 records", spf.len())),
                    "Multiple SPF records are RFC-invalid; merge them into exactly one v=spf1 record.",
                ));
            }
            if !egress_ips.is_empty() {
                let record = spf[0].to_ascii_lowercase();
                let authorized = egress_ips.iter().any(|ip| {
                    record.contains(&format!("ip4:{}", ip.to_ascii_lowercase()))
                        || record.contains(&format!("ip6:{}", ip.to_ascii_lowercase()))
                });
                if authorized {
                    out.push(CheckResult::pass(
                        SPF,
                        &label,
                        "spf_authorizes_ip",
                        Some("egress IP found in ip4/ip6".into()),
                    ));
                } else {
                    out.push(CheckResult::warn(
                        SPF, &label, "spf_authorizes_ip", Some("egress IP not directly in ip4:/ip6:".into()),
                        "The SPF record doesn't directly list the egress IP (it may be covered by an include:); verify the include chain authorizes it.",
                    ));
                }
            }
            out
        }
    }
}
