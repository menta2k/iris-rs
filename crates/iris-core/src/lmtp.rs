//! Where a mailbox server listens for LMTP (spec 042): `host:port` of an inbound route.

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::{DomainError, DomainResult};

/// The kind of an inbound route that delivers to a mailbox server.
pub const KIND: &str = "lmtp";

/// A mailbox server, as written in the destination of an LMTP route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LmtpTarget {
    /// A name or an address; an IPv6 address without its brackets.
    pub host: String,
    pub port: u16,
}

impl LmtpTarget {
    /// # Errors
    /// Says what is wrong with the destination.
    pub fn parse(destination: &str) -> DomainResult<Self> {
        let bad = |what: &str| DomainError::validation(format!("LMTP destination: {what}"));
        let (host, port) = destination
            .trim()
            .rsplit_once(':')
            .filter(|(host, _)| !host.is_empty() && (!host.contains(':') || host.starts_with('[')))
            .ok_or_else(|| bad("give host:port, for example mail.internal:24"))?;
        let port = Some(port)
            .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p > 0)
            .ok_or_else(|| bad("the port must be a number from 1 to 65535"))?;
        let host = match host.strip_prefix('[').map(|h| h.strip_suffix(']')) {
            Some(address) => address
                .filter(|a| a.parse::<Ipv6Addr>().is_ok())
                .ok_or_else(|| bad("the address in brackets is not an IPv6 address"))?,
            None if is_name(host) || host.parse::<Ipv4Addr>().is_ok() => host,
            None => return Err(bad("the host is not a valid name or address")),
        };
        Ok(Self {
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    /// The host as KumoMTA's list of servers wants it.
    #[must_use]
    pub fn server(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }
}

/// A DNS name: labels of letters, digits and hyphens.
fn is_name(host: &str) -> bool {
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    // A name that ends in digits is read as an address by resolvers (`127.1`, `0`).
    let numeric = |l: &str| l.chars().all(|c| c.is_ascii_digit());
    host.len() <= 253 && host.split('.').all(label) && !host.rsplit('.').next().is_some_and(numeric)
}

/// The server of a `forward` route, without its port, for comparing with an LMTP one.
#[must_use]
pub fn host_of(destination: &str) -> String {
    let value = destination.trim().to_ascii_lowercase();
    let host = match value.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None if value.matches(':').count() == 1 => value.split(':').next().unwrap_or_default(),
        None => value.as_str(),
    };
    host.to_string()
}

/// Whether a queue of KumoMTA belongs to an inbound route, so its mail stayed here.
#[must_use]
pub fn is_route_queue(queue: &str) -> bool {
    let name = queue.rsplit_once('@').map_or(queue, |(_, name)| name);
    name.strip_prefix("iris_route_")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(s: &str) -> (String, u16) {
        let t = LmtpTarget::parse(s).unwrap();
        (t.server(), t.port)
    }

    #[test]
    fn names_and_addresses_with_a_port_are_taken() {
        assert_eq!(target("Mail.Internal:24"), ("mail.internal".into(), 24));
        assert_eq!(target(" 10.0.0.5:2424 "), ("10.0.0.5".into(), 2424));
        assert_eq!(target("[fd00::5]:24"), ("[fd00::5]".into(), 24));
        assert_eq!(target("dovecot:24"), ("dovecot".into(), 24));
    }

    #[test]
    fn the_port_is_required_and_in_range() {
        for bad in [
            "mail.internal",
            "mail.internal:",
            "mail.internal:0",
            "mail.internal:65536",
            "mail.internal:x",
            ":24",
        ] {
            assert!(LmtpTarget::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn anything_that_is_not_a_host_is_refused() {
        let long = format!("{}:24", "a.".repeat(127) + "toolong");
        for bad in [
            "mail internal:24",
            "mail'..x:24",
            "mail\n.internal:24",
            "/var/run/dovecot/lmtp",
            "fd00::5:24",
            "[10.0.0.5]:24",
            "-mail.internal:24",
            "http://mail.internal:24",
            "mail.internal:+24",
            "127.1:24",
            "0:24",
            "mail.1:24",
            long.as_str(),
        ] {
            assert!(LmtpTarget::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_server_of_a_forward_route_is_compared_without_its_port() {
        for (destination, host) in [
            ("Relay.Internal:25", "relay.internal"),
            ("10.0.0.5", "10.0.0.5"),
            ("[10.0.0.5]:2525", "10.0.0.5"),
            ("[fd00::5]:25", "fd00::5"),
            ("fd00::5", "fd00::5"),
        ] {
            assert_eq!(host_of(destination), host);
        }
    }

    #[test]
    fn route_queues_are_known_by_their_name() {
        assert!(is_route_queue("iris_route_0"));
        assert!(is_route_queue("bulk@iris_route_12"));
        for other in [
            "gmail.com",
            "iris_route_",
            "iris_route_x",
            "iris_dsn",
            "bulk@gmail.com",
        ] {
            assert!(!is_route_queue(other), "{other}");
        }
    }
}
