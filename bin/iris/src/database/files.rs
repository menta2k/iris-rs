//! What `iris database` writes for PostgreSQL. The same on both servers, apart from the address
//! of the other one, so that a switch changes no file.

use std::net::IpAddr;

/// The login of the standby, and of the remote promotion in `switchover`.
pub const ROLE: &str = "iris_replication";
/// Keeps the WAL that the standby still needs.
pub const SLOT: &str = "iris_standby";

const START: &str = "# iris database: start. Written by `iris database`; do not change.";
const END: &str = "# iris database: end";

/// So that a standby that is gone cannot fill the disk of the primary.
pub const MAX_KEPT_WAL: &str = "10GB";

/// The settings of a standby that must not be lower than on the primary.
pub const AT_LEAST: [&str; 5] = [
    "max_connections",
    "max_worker_processes",
    "max_wal_senders",
    "max_prepared_transactions",
    "max_locks_per_transaction",
];

pub struct Settings<'a> {
    pub other: (IpAddr, u16),
    /// The file with the password. Not the password: PostgreSQL logs changed settings.
    pub passfile: &'a str,
    /// If PostgreSQL does not listen to the network without it.
    pub listen: Option<String>,
    /// libpq 16 and later can insist on it, so that nobody can ask for the password in clear.
    pub require_scram: bool,
    /// Lines of the present file that stay.
    pub keep: Vec<String>,
    pub at_least: Vec<(&'static str, i64)>,
    pub timescaledb: bool,
}

/// `conf.d/iris.conf`.
pub fn settings(s: &Settings) -> String {
    let (host, port) = s.other;
    let mut text = format!(
        "# Written by `iris database`; do not change.\n\
         max_slot_wal_keep_size = '{MAX_KEPT_WAL}'\n\
         # Used only while this server is the standby.\n\
         primary_conninfo = 'host={host} port={port} user={ROLE} passfile={} \
         application_name={SLOT} connect_timeout=5 keepalives_idle=10 keepalives_interval=5 \
         keepalives_count=3{}'\n\
         primary_slot_name = '{SLOT}'\n",
        s.passfile,
        if s.require_scram {
            " require_auth=scram-sha-256"
        } else {
            ""
        }
    );
    if let Some(listen) = &s.listen {
        text += &format!("listen_addresses = '{}'\n", listen.replace('\'', ""));
    }
    for line in &s.keep {
        text += &format!("{line}\n");
    }
    for (name, value) in &s.at_least {
        text += &format!("{name} = {value}\n");
    }
    if s.timescaledb {
        text += "shared_preload_libraries = 'timescaledb'\n";
    }
    text
}

/// The file with the password.
pub fn passfile(password: &str) -> String {
    format!("*:*:*:{ROLE}:{password}\n")
}

fn network(ip: &IpAddr) -> String {
    format!("{ip}/{}", if ip.is_ipv4() { 32 } else { 128 })
}

/// `pg_hba.conf` with the lines of Iris at the top, where the first match counts.
/// `servers`: both database servers; `nodes`: all nodes of Iris.
pub fn access(
    text: &str,
    login: (&str, &str),
    servers: &[IpAddr],
    nodes: &[IpAddr],
) -> Result<String, String> {
    let (user, database) = login;
    // PostgreSQL gives some characters a meaning also between quotes.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    if [user, database].iter().any(|n| !n.chars().all(plain)) {
        return Err(
            "the name of the database or its user has a character that is not allowed".into(),
        );
    }
    let mut lines = vec![START.to_string()];
    for ip in servers.iter().map(network) {
        lines.push(format!("host replication {ROLE} {ip} scram-sha-256"));
        lines.push(format!("host postgres {ROLE} {ip} scram-sha-256"));
    }
    // Despite its name, `md5` also accepts passwords that are stored for SCRAM.
    for ip in nodes.iter().map(network) {
        lines.push(format!("host \"{database}\" \"{user}\" {ip} md5"));
    }
    lines.push(END.to_string());
    Ok(lines.join("\n") + "\n" + &without_ours(text)?)
}

fn without_ours(text: &str) -> Result<String, String> {
    let Some((before, rest)) = text.split_once(START) else {
        return Ok(text.into());
    };
    let (_, after) = rest
        .split_once(END)
        .ok_or_else(|| format!("pg_hba.conf has the line \"{START}\" but not \"{END}\""))?;
    Ok(format!("{before}{}", after.trim_start_matches('\n')))
}

/// What a present `conf.d/iris.conf` sets for this server as a standby. `prepare` runs again
/// there after a switch, and must not lose it.
pub fn kept(text: &str) -> Vec<String> {
    let names = AT_LEAST.iter().copied().chain(["shared_preload_libraries"]);
    let names: Vec<_> = names.collect();
    let ours = |l: &&str| {
        let name = l.split_once('=').map(|(name, _)| name.trim());
        name.is_some_and(|n| names.contains(&n))
    };
    text.lines().filter(ours).map(Into::into).collect()
}

/// `listen_addresses` with `ip`. `None` if PostgreSQL listens there already.
pub fn listen(present: &str, ip: IpAddr) -> Option<String> {
    let any = if ip.is_ipv4() { "0.0.0.0" } else { "::" };
    let own = ip.to_string();
    let mut all: Vec<&str> = present.split(',').map(str::trim).collect();
    all.retain(|l| !l.is_empty());
    if all.iter().any(|l| *l == "*" || *l == any || *l == own) {
        return None;
    }
    all.push(&own);
    Some(all.join(","))
}

/// A field of `pg_controldata`.
pub fn control(text: &str, field: &str) -> Option<String> {
    let line = text.lines().find_map(|l| l.strip_prefix(field))?;
    Some(line.strip_prefix(':')?.trim().to_string())
}

/// A position in the WAL like `1/A04F98`.
pub fn position(text: &str) -> Option<i64> {
    let (high, low) = text.split_once('/')?;
    let part = |t| i64::from_str_radix(t, 16).ok();
    Some((part(high)? << 32) + part(low)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_is_replaced_and_other_lines_stay() {
        let ip = |t: &str| t.parse::<IpAddr>().unwrap();
        let own = "local all postgres peer\nhost all all 0.0.0.0/0 reject\n";
        let of =
            |text: &str, nodes: &[IpAddr]| access(text, ("iris", "mail"), &[ip("10.0.0.1")], nodes);
        let one = of(own, &[ip("10.0.0.1"), ip("fd00::2")]).unwrap();
        assert!(one.starts_with(START) && one.ends_with(own), "{one}");
        assert!(one.contains("host replication iris_replication 10.0.0.1/32 scram-sha-256\n"));
        assert!(one.contains("host \"mail\" \"iris\" fd00::2/128 md5\n"));
        let two = of(&one, &[ip("10.0.0.3")]).unwrap();
        assert!(two.contains("10.0.0.3/32") && !two.contains("fd00::2"));
        assert!(two.ends_with(own) && two.matches(START).count() == 1);
        assert_eq!(of(&two, &[ip("10.0.0.3")]).unwrap(), two);
        assert!(of(&one.replace(END, ""), &[]).is_err());
        for bad in ["a\"b", "/x", "a b"] {
            assert!(access("", (bad, "c"), &[], &[]).is_err());
        }
    }

    #[test]
    fn settings_of_a_standby() {
        let text = settings(&Settings {
            other: ("10.0.0.2".parse().unwrap(), 5433),
            passfile: "/etc/p",
            listen: listen("localhost", "10.0.0.1".parse().unwrap()),
            require_scram: true,
            keep: vec![],
            at_least: vec![("max_connections", 200)],
            timescaledb: true,
        });
        for line in [
            "listen_addresses = 'localhost,10.0.0.1'",
            "max_connections = 200",
            "shared_preload_libraries = 'timescaledb'",
            "primary_slot_name = 'iris_standby'",
        ] {
            assert!(text.lines().any(|l| l == line), "{line}\n{text}");
        }
        assert_eq!(kept(&text).len(), 2);
        assert!(kept(&text)[0].starts_with("max_connections"));
        assert!(text.contains("keepalives_count=3 require_auth=scram-sha-256'"));
        for there in ["*", "10.0.0.1, localhost", "0.0.0.0"] {
            assert_eq!(listen(there, "10.0.0.1".parse().unwrap()), None);
        }
        assert!(text.contains("'host=10.0.0.2 port=5433 user=iris_replication passfile=/etc/p "));
    }

    #[test]
    fn control_data() {
        let text = "Database system identifier:           77\nLatest checkpoint location:   1/A0\n";
        assert_eq!(control(text, "Database system identifier").unwrap(), "77");
        let at = control(text, "Latest checkpoint location").unwrap();
        assert_eq!(position(&at), Some((1 << 32) + 0xA0));
        assert_eq!(control(text, "Latest"), None);
        assert_eq!(position("x"), None);
    }
}
