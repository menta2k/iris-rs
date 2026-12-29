//! The members of a Valkey cluster, and moving a main instance (spec 034).
//!
//! It uses short connections of its own to one member each: the shared one spreads commands
//! over the cluster, and does not work while the cluster has a problem.

use std::collections::HashMap;
use std::time::Duration;

use iris_core::valkey_state::{ValkeyMember, ValkeyState};
use iris_core::DomainError;
use redis::aio::MultiplexedConnection;
use redis::{AsyncConnectionConfig, Client, ConnectionAddr, IntoConnectionInfo};

const ANSWERS_WITHIN: Duration = Duration::from_secs(2);

fn failed(e: &redis::RedisError) -> DomainError {
    // Not the whole error: it can name the connection, and that contains the password.
    DomainError::dependency(format!("valkey: {}", e.category()))
}

async fn connect(client: &Client) -> Result<MultiplexedConnection, DomainError> {
    let config = AsyncConnectionConfig::new()
        .set_connection_timeout(ANSWERS_WITHIN)
        .set_response_timeout(ANSWERS_WITHIN);
    client
        .get_multiplexed_async_connection_with_config(&config)
        .await
        .map_err(|e| failed(&e))
}

async fn ask(conn: &mut MultiplexedConnection, words: &[&str]) -> Result<String, DomainError> {
    let mut cmd = redis::cmd(words[0]);
    for word in &words[1..] {
        cmd.arg(*word);
    }
    cmd.query_async(conn).await.map_err(|e| failed(&e))
}

/// The value of a line `name:value`.
fn field<'a>(info: &'a str, name: &str) -> Option<&'a str> {
    info.lines()
        .find_map(|l| l.trim().strip_prefix(name)?.strip_prefix(':'))
}

fn slots(ranges: &[&str]) -> u32 {
    let size = |range: &&str| {
        // `[slot->-node]` is a slot that moves now; its range counts already.
        if range.starts_with('[') {
            return 0;
        }
        let (first, last) = range.split_once('-').unwrap_or((range, range));
        match (first.parse::<u32>(), last.parse::<u32>()) {
            (Ok(first), Ok(last)) if last >= first => last - first + 1,
            _ => 0,
        }
    };
    ranges.iter().map(size).sum()
}

/// The answer to `CLUSTER NODES`: `id ip:port@bus[,name] flags main ping pong epoch link slot…`.
fn members(answer: &str) -> Vec<ValkeyMember> {
    let lines: Vec<Vec<&str>> = answer
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .filter(|f| f.len() >= 8)
        .collect();
    let address = |f: &[&str]| f[1].split(['@', ',']).next().unwrap_or("").to_string();
    let by_id: HashMap<&str, String> = lines.iter().map(|f| (f[0], address(f))).collect();
    let mut found: Vec<ValkeyMember> = lines
        .iter()
        .filter(|f| !f[2].split(',').any(|flag| flag == "handshake"))
        .map(|f| {
            let is = |name: &str| f[2].split(',').any(|flag| flag == name);
            let itself = is("myself");
            ValkeyMember {
                address: address(f),
                copy_of: is("slave").then(|| by_id.get(f[3]).cloned().unwrap_or_default()),
                slots: slots(&f[8..]),
                up: itself || !(is("fail") || is("fail?") || is("noaddr") || f[7] != "connected"),
                follows: true,
            }
        })
        .collect();
    found.sort_by(|a, b| a.address.cmp(&b.address));
    found
}

async fn state_from(seed: &str) -> Result<ValkeyState, DomainError> {
    let client = Client::open(seed).map_err(|e| failed(&e))?;
    let mut conn = connect(&client).await?;
    let nodes = ask(&mut conn, &["CLUSTER", "NODES"]).await?;
    let info = ask(&mut conn, &["CLUSTER", "INFO"]).await?;
    let problem = match field(&info, "cluster_state") {
        Some("ok") => None,
        other => Some(format!("cluster_state is {}", other.unwrap_or("unknown"))),
    };
    let mut members = members(&nodes);
    let mut asked = tokio::task::JoinSet::new();
    for (i, m) in members.iter_mut().enumerate() {
        if m.up && m.copy_of.is_some() {
            m.follows = false;
            let (seed, address) = (seed.to_string(), m.address.clone());
            asked.spawn(async move { (i, copy_at(&seed, &address).await.is_ok()) });
        }
    }
    while let Some(Ok((i, follows))) = asked.join_next().await {
        members[i].follows = follows;
    }
    Ok(ValkeyState { members, problem })
}

/// A connection to the copy at `address`, if it follows its main instance. `seed` gives the
/// password.
async fn copy_at(seed: &str, address: &str) -> Result<MultiplexedConnection, DomainError> {
    let bad = || DomainError::dependency(format!("valkey: {address} is not an address"));
    let (host, port) = address.rsplit_once(':').ok_or_else(bad)?;
    let port = port.parse().map_err(|_| bad())?;
    let mut target = seed.into_connection_info().map_err(|e| failed(&e))?;
    target.addr = ConnectionAddr::Tcp(host.into(), port);
    let client = Client::open(target).map_err(|e| failed(&e))?;
    let mut conn = connect(&client).await?;
    let info = ask(&mut conn, &["INFO", "replication"]).await?;
    if field(&info, "role") == Some("slave") && field(&info, "master_link_status") == Some("up") {
        return Ok(conn);
    }
    Err(DomainError::dependency(format!(
        "valkey: {address} does not follow its main instance"
    )))
}

/// The cluster as the first of the `seeds` that answers sees it.
///
/// # Errors
/// None of them answers.
pub async fn state(seeds: &[String]) -> Result<ValkeyState, DomainError> {
    let mut last = DomainError::dependency("valkey: no address is configured");
    for seed in seeds {
        match state_from(seed).await {
            Ok(state) => return Ok(state),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Makes the copy at `address` a main instance. Its present one stops writes until the copy has
/// everything, so nothing is lost. `seed` gives the password.
///
/// # Errors
/// The copy does not answer, does not follow its main instance, or refuses.
pub async fn make_main(seed: &str, address: &str) -> Result<(), DomainError> {
    let mut conn = copy_at(seed, address).await?;
    ask(&mut conn, &["CLUSTER", "FAILOVER"]).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODES: &str = "\
aa 10.0.0.1:7379@17379 myself,master - 0 0 1 connected 0-5460
bb 10.0.0.2:7379@17379,iris-2 slave cc 0 1 7 connected
cc 10.0.0.3:7380@17380 master - 0 1 7 connected 5461-10922 16383 [77->-aa]
dd 10.0.0.3:7379@17379 master,fail - 1 1 3 disconnected 10923-16382
ee 10.0.0.1:7380@17380 slave,fail? dd 1 1 3 connected
ff :0@0 master,noaddr - 1 1 3 disconnected
gg 10.0.0.9:7379@17379 handshake - 0 0 0 connected
";

    #[test]
    fn reads_the_members() {
        let found = members(NODES);
        let get = |a: &str| found.iter().find(|m| m.address == a).unwrap();
        assert_eq!(found.len(), 6, "not the one that is only being added");
        assert_eq!(get("10.0.0.1:7379").slots, 5461);
        assert_eq!(get("10.0.0.3:7380").slots, 5463);
        let copy = get("10.0.0.2:7379");
        assert_eq!(copy.copy_of.as_deref(), Some("10.0.0.3:7380"));
        assert!(copy.up && get("10.0.0.1:7379").up);
        for down in ["10.0.0.3:7379", "10.0.0.1:7380", ":0"] {
            assert!(!get(down).up, "{down}");
        }
        assert!(members("").is_empty() && members("ERR no").is_empty());
    }

    #[test]
    fn reads_a_field() {
        let info = "cluster_state:ok\r\ncluster_slots_ok:16384\r\n";
        assert_eq!(field(info, "cluster_state"), Some("ok"));
        assert_eq!(field(info, "cluster_slots"), None);
    }

    #[tokio::test]
    async fn an_error_does_not_contain_the_password() {
        let seeds = ["redis://:hunter2@127.0.0.1:1".to_string()];
        let text = state(&seeds).await.unwrap_err().to_string();
        assert!(!text.contains("hunter2"), "{text}");
        let text = make_main(&seeds[0], "127.0.0.1:1").await.unwrap_err();
        assert!(!text.to_string().contains("hunter2"));
        assert!(make_main(&seeds[0], "nonsense").await.is_err());
    }
}
