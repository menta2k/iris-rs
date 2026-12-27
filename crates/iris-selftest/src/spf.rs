//! Evaluates an SPF record for one sending address (RFC 7208), as receivers do. Macros and
//! `exists`/`ptr` are not evaluated; when they could decide, the answer is unsure.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use crate::probe::{DnsProbe, ProbeResult};

/// Receivers give up after that many DNS lookups, and the record counts as invalid.
const MAX_LOOKUPS: usize = 10;
/// The same for lookups that find nothing.
const MAX_EMPTY: usize = 2;
const MAX_MX: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpfVerdict {
    Authorized,
    NotAuthorized,
    /// Receivers ignore or reject the record.
    Invalid(String),
    Unsure(String),
}

/// The SPF records among these TXT records.
#[must_use]
pub fn spf_records(txts: &[String]) -> Vec<String> {
    let is_spf = |t: &&String| {
        t.split_whitespace()
            .next()
            .is_some_and(|v| v.eq_ignore_ascii_case("v=spf1"))
    };
    txts.iter().filter(is_spf).cloned().collect()
}

/// Whether receivers can check the address at all: behind NAT it is another one.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !(v4.is_private() || v4.is_loopback() || v4.is_link_local()),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            !(v6.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80)
        }
    }
}

/// Evaluates for several addresses, asking for each name only once.
pub struct Evaluator<'a> {
    dns: &'a dyn DnsProbe,
    txt: HashMap<String, ProbeResult<Vec<String>>>,
    ips: HashMap<String, ProbeResult<Vec<IpAddr>>>,
    mx: HashMap<String, ProbeResult<Vec<String>>>,
    lookups: usize,
    empty: usize,
    unsure: Option<String>,
}

impl std::fmt::Debug for Evaluator<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Evaluator").finish_non_exhaustive()
    }
}

/// Whether a matching mechanism allows the sender.
type Match = Option<bool>;
type Walk<'b> = Pin<Box<dyn Future<Output = Result<Match, SpfVerdict>> + Send + 'b>>;

impl<'a> Evaluator<'a> {
    #[must_use]
    pub fn new(dns: &'a dyn DnsProbe) -> Self {
        Self {
            dns,
            txt: HashMap::new(),
            ips: HashMap::new(),
            mx: HashMap::new(),
            lookups: 0,
            empty: 0,
            unsure: None,
        }
    }

    pub async fn verdict(&mut self, domain: &str, ip: IpAddr) -> SpfVerdict {
        self.lookups = 0;
        self.empty = 0;
        self.unsure = None;
        match (
            self.walk(domain.to_ascii_lowercase(), ip).await,
            self.unsure.take(),
        ) {
            (Err(verdict), _) => verdict,
            (Ok(Some(true)), _) => SpfVerdict::Authorized,
            (Ok(_), Some(why)) => SpfVerdict::Unsure(why),
            (Ok(_), None) => SpfVerdict::NotAuthorized,
        }
    }

    fn walk(&mut self, domain: String, ip: IpAddr) -> Walk<'_> {
        Box::pin(async move {
            let records = spf_records(&self.texts(&domain).await?);
            let [record] = &records[..] else {
                return Err(SpfVerdict::Invalid(format!(
                    "{domain} has {} SPF records instead of one",
                    records.len()
                )));
            };
            let mut redirect = None;
            for term in record.split_whitespace().skip(1) {
                let term = term.to_ascii_lowercase();
                if let Some(target) = term.strip_prefix("redirect=") {
                    redirect = Some(target.to_string());
                    continue;
                }
                let name_end = term.find([':', '/', '=']).unwrap_or(term.len());
                if term[name_end..].starts_with('=') {
                    continue; // another modifier, such as `exp=`
                }
                let (allows, mechanism) = match term.as_bytes().first() {
                    Some(b'+') => (true, &term[1..]),
                    Some(b'-' | b'~' | b'?') => (false, &term[1..]),
                    _ => (true, &term[..]),
                };
                if self.matches(mechanism, &domain, ip).await? {
                    return Ok(Some(allows));
                }
            }
            match redirect {
                Some(target) if target.contains('%') => {
                    self.unsure = Some(format!("redirect={target} uses a macro"));
                    Ok(None)
                }
                Some(target) => {
                    self.count()?;
                    self.walk(target, ip).await
                }
                None => Ok(None),
            }
        })
    }

    async fn matches(
        &mut self,
        mechanism: &str,
        domain: &str,
        ip: IpAddr,
    ) -> Result<bool, SpfVerdict> {
        let invalid = || SpfVerdict::Invalid(format!("\"{mechanism}\" in {domain}"));
        let end = mechanism.find([':', '/']).unwrap_or(mechanism.len());
        let (name, rest) = mechanism.split_at(end);
        let value = rest.strip_prefix(':').unwrap_or("");
        if value.contains('%') || matches!(name, "exists" | "ptr") {
            self.count()?;
            self.unsure = Some(format!(
                "Iris does not evaluate \"{mechanism}\" in {domain}"
            ));
            return Ok(false);
        }
        match name {
            "all" => Ok(true),
            "ip4" | "ip6" => {
                let (net, bits) = value.split_once('/').unwrap_or((value, ""));
                let net: IpAddr = net.parse().map_err(|_| invalid())?;
                if net.is_ipv4() != (name == "ip4") {
                    return Err(invalid());
                }
                let bits = prefix(bits, net).ok_or_else(invalid)?;
                Ok(in_network(ip, net, bits))
            }
            "a" | "mx" => {
                self.count()?;
                // `a`, `a:host`, `a/24`, `a:host/24//64`
                let (host, bits) = match rest.find('/') {
                    Some(at) => (&rest[..at], &rest[at + 1..]),
                    None => (rest, ""),
                };
                let host = host.strip_prefix(':').unwrap_or(domain).to_string();
                let (v4, v6) = match bits.split_once("//") {
                    Some(both) => both,
                    None => bits.strip_prefix('/').map_or((bits, ""), |v6| ("", v6)),
                };
                let hosts = if name == "mx" {
                    self.exchanges(&host).await?
                } else {
                    vec![host]
                };
                if hosts.len() > MAX_MX {
                    return Err(SpfVerdict::Invalid(format!(
                        "\"{mechanism}\" in {domain} has more than {MAX_MX} mail servers"
                    )));
                }
                if hosts.is_empty() {
                    self.found_nothing()?;
                }
                for host in hosts {
                    let addresses = self.addresses(&host).await?;
                    if addresses.is_empty() {
                        self.found_nothing()?;
                    }
                    for found in addresses {
                        let bits = prefix(if found.is_ipv4() { v4 } else { v6 }, found);
                        if in_network(ip, found, bits.ok_or_else(invalid)?) {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            }
            "include" if !value.is_empty() => {
                self.count()?;
                Ok(self.walk(value.to_string(), ip).await? == Some(true))
            }
            _ => Err(invalid()),
        }
    }

    fn count(&mut self) -> Result<(), SpfVerdict> {
        self.lookups += 1;
        if self.lookups > MAX_LOOKUPS {
            return Err(SpfVerdict::Invalid(format!(
                "it needs more than {MAX_LOOKUPS} DNS lookups, so receivers ignore it"
            )));
        }
        Ok(())
    }

    fn found_nothing(&mut self) -> Result<(), SpfVerdict> {
        self.empty += 1;
        if self.empty > MAX_EMPTY {
            return Err(SpfVerdict::Invalid(format!(
                "more than {MAX_EMPTY} of its DNS lookups find nothing, so receivers ignore it"
            )));
        }
        Ok(())
    }

    async fn texts(&mut self, name: &str) -> Result<Vec<String>, SpfVerdict> {
        if !self.txt.contains_key(name) {
            let found = self.dns.txt(name).await;
            self.txt.insert(name.to_string(), found);
        }
        known(name, &self.txt[name])
    }

    async fn addresses(&mut self, name: &str) -> Result<Vec<IpAddr>, SpfVerdict> {
        if !self.ips.contains_key(name) {
            let found = self.dns.lookup_ip(name).await;
            self.ips.insert(name.to_string(), found);
        }
        known(name, &self.ips[name])
    }

    async fn exchanges(&mut self, name: &str) -> Result<Vec<String>, SpfVerdict> {
        if !self.mx.contains_key(name) {
            let found = self.dns.mx(name).await;
            self.mx.insert(name.to_string(), found);
        }
        let hosts = known(name, &self.mx[name])?;
        Ok(hosts
            .iter()
            .map(|h| h.trim_end_matches('.').to_string())
            .collect())
    }
}

fn known<T: Clone>(name: &str, found: &ProbeResult<T>) -> Result<T, SpfVerdict> {
    found
        .clone()
        .map_err(|e| SpfVerdict::Unsure(format!("{name}: {e}")))
}

/// The number of fixed bits; without one, all of them.
fn prefix(bits: &str, net: IpAddr) -> Option<u8> {
    let max = if net.is_ipv4() { 32 } else { 128 };
    if bits.is_empty() {
        return Some(max);
    }
    bits.parse().ok().filter(|b| *b <= max)
}

fn in_network(ip: IpAddr, net: IpAddr, bits: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0);
            u32::from(a) & mask == u32::from(b) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(bits)).unwrap_or(0);
            u128::from(a) & mask == u128::from(b) & mask
        }
        _ => false,
    }
}
