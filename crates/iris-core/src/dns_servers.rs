//! The DNS servers that the checks ask (Self Test, Domain Health, the setup of a sending
//! domain), when they should not ask the resolver of the node.

use std::net::{IpAddr, SocketAddr};

use crate::error::DomainError;

/// More than this gains nothing: the next one is only asked when one fails.
pub const MAX_DNS_SERVERS: usize = 4;
const DNS_PORT: u16 = 53;

/// Read entries written as `ip` or `ip:port`; port 53 unless one is given. Empty
/// entries are left out, and a server named twice counts once.
///
/// # Errors
/// A validation error that names the first entry that is no address, or says that
/// there are too many.
pub fn parse_dns_servers(entries: &[String]) -> Result<Vec<SocketAddr>, DomainError> {
    let mut servers = Vec::new();
    for entry in entries.iter().map(|e| e.trim()).filter(|e| !e.is_empty()) {
        let server = entry
            .parse::<SocketAddr>()
            .or_else(|_| {
                entry
                    .parse::<IpAddr>()
                    .map(|ip| SocketAddr::new(ip, DNS_PORT))
            })
            .map_err(|_| {
                DomainError::validation(format!(
                    "\"{entry}\" is not a DNS server address: use an IP such as 1.1.1.1, or ip:port"
                ))
            })?;
        if !servers.contains(&server) {
            servers.push(server);
        }
    }
    if servers.len() > MAX_DNS_SERVERS {
        return Err(DomainError::validation(format!(
            "at most {MAX_DNS_SERVERS} DNS servers"
        )));
    }
    Ok(servers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(entries: &[&str]) -> Result<Vec<String>, DomainError> {
        let entries: Vec<String> = entries.iter().map(ToString::to_string).collect();
        parse_dns_servers(&entries).map(|s| s.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn addresses_get_port_53_unless_one_is_given() {
        assert_eq!(
            parsed(&[
                " 1.1.1.1 ",
                "8.8.8.8:5353",
                "2606:4700:4700::1111",
                "",
                "1.1.1.1:53"
            ])
            .unwrap(),
            ["1.1.1.1:53", "8.8.8.8:5353", "[2606:4700:4700::1111]:53"]
        );
        assert!(parsed(&[]).unwrap().is_empty());
    }

    #[test]
    fn names_and_too_many_are_refused() {
        let error = parsed(&["one.one.one.one"]).unwrap_err().to_string();
        assert!(error.contains("one.one.one.one"), "{error}");
        assert!(parsed(&["1.1.1.1", "1.0.0.1", "8.8.8.8", "8.8.4.4", "9.9.9.9"]).is_err());
    }
}
