//! `data.database.hosts`: the servers that hold a copy of the database (spec 032).

use iris_core::DomainError;

/// The port of PostgreSQL if none is given.
const DEFAULT_PORT: u16 = 5432;

/// Name or address, and port, of `host`, `host:port` or `[address]:port`.
///
/// # Errors
/// Returns a validation error if it is none of these.
pub fn parse_host(text: &str) -> Result<(String, u16), DomainError> {
    let bad = || {
        DomainError::validation(format!(
            "data.database.hosts: '{text}' is not host or host:port"
        ))
    };
    let text = text.trim();
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let (host, port) = rest.split_once(']').ok_or_else(bad)?;
            (host, port.strip_prefix(':'))
        }
        // More than one colon: an address without a port.
        None if text.matches(':').count() == 1 => {
            let (host, port) = text.split_once(':').ok_or_else(bad)?;
            (host, Some(port))
        }
        None => (text, None),
    };
    let port = match port {
        Some(port) => port.parse().map_err(|_| bad())?,
        None => DEFAULT_PORT,
    };
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_');
    if host.is_empty() || !host.chars().all(valid) || port == 0 {
        return Err(bad());
    }
    Ok((host.to_ascii_lowercase(), port))
}

/// Three servers at most, one on each node of the smallest cluster that can lose one.
pub(crate) fn validate_hosts(hosts: &[String]) -> Result<(), DomainError> {
    let parsed = hosts
        .iter()
        .map(|h| parse_host(h))
        .collect::<Result<Vec<_>, _>>()?;
    if parsed.len() > 3 {
        return Err(DomainError::validation(
            "data.database.hosts: at most three servers, the primary and two standbys",
        ));
    }
    if (1..parsed.len()).any(|i| parsed[..i].contains(&parsed[i])) {
        return Err(DomainError::validation(
            "data.database.hosts: two entries are the same server",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        let ok = |text: &str| parse_host(text).unwrap();
        assert_eq!(ok("10.0.0.1"), ("10.0.0.1".into(), 5432));
        assert_eq!(ok(" DB-1.example:5433 "), ("db-1.example".into(), 5433));
        assert_eq!(ok("[fd00::1]:5433"), ("fd00::1".into(), 5433));
        assert_eq!(ok("fd00::1"), ("fd00::1".into(), 5432));
        for bad in ["", ":5432", "a:b", "a:0", "[::1", "a b", "u@h", "h/db"] {
            assert!(parse_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn three_different_servers_at_most() {
        let check = |hosts: &[&str]| {
            validate_hosts(&hosts.iter().map(ToString::to_string).collect::<Vec<_>>())
        };
        assert!(check(&[]).is_ok());
        assert!(check(&["a"]).is_ok());
        assert!(check(&["a", "b"]).is_ok());
        assert!(check(&["a", "A:5432"]).is_err());
        assert!(check(&["a", "b", "c"]).is_ok());
        assert!(check(&["a", "b", "a"]).is_err());
        assert!(check(&["a", "b", "c", "d"]).is_err());
    }
}
