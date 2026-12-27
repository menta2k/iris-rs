//! Which addresses a notification may reach. Without this, whoever may configure
//! one could make Iris talk to services that only Iris can reach.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use iris_core::{DomainError, DomainResult};

pub(crate) fn permitted(ip: IpAddr, allow_private: bool) -> DomainResult<()> {
    match refusal(ip, allow_private) {
        None => Ok(()),
        Some(reason) => Err(DomainError::validation(format!(
            "sending to {ip} is refused, because it {reason}"
        ))),
    }
}

/// The addresses of `host`, a name or an address, all of which have to be permitted.
pub(crate) async fn resolve(
    host: &str,
    port: u16,
    allow_private: bool,
    timeout: Duration,
) -> DomainResult<Vec<SocketAddr>> {
    let host = host.trim_matches(['[', ']']);
    let unknown = |e: String| DomainError::upstream(format!("cannot resolve {host}: {e}"));
    let found = tokio::time::timeout(timeout, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| unknown("no answer in time".into()))?
        .map_err(|e| unknown(e.to_string()))?;
    let addresses: Vec<_> = found.collect();
    for a in &addresses {
        permitted(a.ip(), allow_private)?;
    }
    if addresses.is_empty() {
        return Err(unknown("it has no address".into()));
    }
    Ok(addresses)
}

/// Why webhooks to `ip` are refused, if they are.
pub(crate) fn refusal(ip: IpAddr, allow_private: bool) -> Option<&'static str> {
    let ip = plain(ip);
    match ip {
        IpAddr::V4(v4) => v4_refusal(v4, allow_private),
        IpAddr::V6(v6) => v6_refusal(v6, allow_private),
    }
}

/// The IPv4 address inside of an IPv6 one, for the forms that lead to it.
fn plain(ip: IpAddr) -> IpAddr {
    let IpAddr::V6(v6) = ip else { return ip };
    if let Some(v4) = v6.to_ipv4_mapped() {
        return v4.into();
    }
    let s = v6.segments();
    let embedded = |high: u16, low: u16| {
        let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
        IpAddr::V4(Ipv4Addr::new(a, b, c, d))
    };
    match s {
        // NAT64, also with a local prefix, and 6to4.
        [0x64, 0xff9b, 0 | 1, _, _, _, high, low] => embedded(high, low),
        [0x2002, high, low, ..] => embedded(high, low),
        _ => ip,
    }
}

fn v4_refusal(ip: Ipv4Addr, allow_private: bool) -> Option<&'static str> {
    let [a, b, ..] = ip.octets();
    if ip.is_link_local() {
        return Some("is link-local");
    }
    if ip.is_multicast() || ip.is_broadcast() || a == 0 || a >= 240 {
        return Some("is not a host");
    }
    let shared = a == 100 && (64..128).contains(&b);
    let internal = ip.is_loopback() || ip.is_private() || shared;
    (internal && !allow_private).then_some("is private")
}

fn v6_refusal(ip: Ipv6Addr, allow_private: bool) -> Option<&'static str> {
    let first = ip.segments()[0];
    if first & 0xffc0 == 0xfe80 {
        return Some("is link-local");
    }
    if ip.is_unspecified() || ip.is_multicast() {
        return Some("is not a host");
    }
    let internal = ip.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfec0;
    (internal && !allow_private).then_some("is private")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_unless_allowed() {
        let refused = |ip: &str, allow| refusal(ip.parse().unwrap(), allow).is_some();
        for ip in ["93.184.216.34", "2606:2800:220:1::1"] {
            assert!(!refused(ip, false), "{ip}");
        }
        let internal = [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "fec0::1",
            "64:ff9b:1::a00:1",
        ];
        for ip in internal {
            assert!(refused(ip, false), "{ip}");
            assert!(!refused(ip, true), "{ip}");
        }
        let never = [
            "169.254.169.254",
            "::ffff:169.254.169.254",
            "fe80::1",
            "0.0.0.0",
            "::",
            "224.0.0.1",
            "255.255.255.255",
            "ff02::1",
        ];
        for ip in never {
            assert!(refused(ip, true), "{ip}");
        }
    }
}
