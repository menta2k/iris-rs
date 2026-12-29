//! What all commands of `iris database` need to know.

use std::io::{BufRead, IsTerminal, Write};
use std::net::IpAddr;
use std::time::Duration;

use hmac::{Hmac, Mac};
use iris_cluster::database::{confirmed, DatabasePeers, Known, PeerAnswer, Timelines};
use iris_cluster::raft::NodePeers;
use iris_config::Config;
use iris_db::follow::{choose, ours, probe, Choice, Host as Server, Server as Found};
use sha2::Sha256;
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::ConnectOptions;

use super::args::Options;
use super::files::ROLE;
use crate::host::Host;
use crate::service_config;

const CONNECTS_WITHIN: Duration = Duration::from_secs(5);

pub struct Context {
    pub options: Options,
    pub servers: Vec<Server>,
    /// The addresses of `servers`.
    pub ips: Vec<IpAddr>,
    /// Which of both is this one. `None` on a node without a database.
    here: Option<usize>,
    /// The addresses of all nodes of Iris.
    pub nodes: Vec<IpAddr>,
    /// Of the role for the replication.
    pub password: String,
    pub timelines: Timelines,
    peers: NodePeers,
}

/// What both servers and the other nodes say.
pub struct View {
    pub found: Vec<Option<Found>>,
    pub answers: Vec<(String, Option<PeerAnswer>)>,
    pub known: i32,
}

impl View {
    /// The current primary, or why there is none.
    pub fn primary(&self) -> Result<usize, String> {
        match choose(&self.found, self.known) {
            Choice::Use(i) => Ok(i),
            Choice::None(problem) => Err(problem),
        }
    }

    /// Whether more than half of the nodes, with this one, answer.
    pub fn enough_nodes(&self) -> bool {
        let answering = self.answers.iter().filter(|(_, a)| a.is_some()).count();
        (answering + 1) * 2 > self.answers.len() + 1
    }
}

/// Both nodes can compute it, so it is stored and sent nowhere else.
fn password(secret: &str) -> Result<String, String> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| format!("password: {e}"))?;
    mac.update(b"iris database replication");
    let bytes = mac.finalize().into_bytes();
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

async fn resolve(host: &str) -> Result<IpAddr, String> {
    if let Ok(ip) = host.trim_matches(['[', ']']).parse() {
        return Ok(ip);
    }
    let found = tokio::net::lookup_host((host, 0)).await;
    let mut found = found.map_err(|e| format!("the address of {host}: {e}"))?;
    let first = found.next().ok_or(format!("{host} has no address"))?;
    Ok(first.ip())
}

/// The host in `node@url` or `node@host:port`.
fn peer_host(peer: &str) -> Result<String, String> {
    let bad = || format!("cluster peer '{peer}' has no address");
    let (_, address) = peer.split_once('@').ok_or_else(bad)?;
    let address = address.trim();
    let url = if address.contains("://") {
        address.to_string()
    } else {
        format!("http://{address}")
    };
    let url = reqwest::Url::parse(&url).map_err(|_| bad())?;
    url.host_str().map(Into::into).ok_or_else(bad)
}

impl Context {
    pub async fn load(host: &dyn Host, options: Options) -> Result<Self, String> {
        let cfg: Config = service_config::load(host, &options.config, &options.env_file)?;
        if !cfg.cluster.enabled {
            return Err("this needs a cluster of Iris nodes (cluster.enabled)".into());
        }
        let servers = super::servers(&cfg).map_err(|e| e.message)?;
        if servers.len() != 2 {
            return Err(
                "set both database servers first, the same on all nodes, for example \
                 IRIS_DATABASE_HOSTS=10.0.0.11:5432,10.0.0.12:5432 in /etc/iris/iris.env"
                    .into(),
            );
        }
        let mut ips = vec![];
        for s in &servers {
            ips.push(resolve(s.options.get_host()).await?);
        }
        let local: Vec<IpAddr> = host.addresses().into_iter().map(|(_, ip)| ip).collect();
        let mut nodes = ips.clone();
        for peer in &cfg.cluster.peers {
            nodes.push(resolve(&peer_host(peer)?).await?);
        }
        nodes.sort();
        nodes.dedup();
        // The service runs in `/`.
        let folder = super::data_folder(&cfg);
        // Iris makes it, as its own user.
        if !std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir()) {
            return Err(format!(
                "{} is not a folder: start Iris on this node first, and check cluster.data_dir",
                folder.display()
            ));
        }
        Ok(Self {
            here: ips.iter().position(|ip| local.contains(ip)),
            password: password(&cfg.cluster.secret)?,
            timelines: Timelines::open(&folder).map_err(|e| e.message)?,
            peers: NodePeers::new(&cfg.cluster).map_err(|e| e.message)?,
            options,
            servers,
            ips,
            nodes,
        })
    }

    /// The index of this server and of the other one.
    pub fn both(&self) -> Result<(usize, usize), String> {
        let here = self.here.ok_or_else(|| {
            format!(
                "this node is neither {} nor {}",
                self.servers[0].address, self.servers[1].address
            )
        })?;
        Ok((here, 1 - here))
    }

    pub async fn probe(&self, server: usize) -> Option<Found> {
        probe(&self.servers[server].options).await
    }

    /// Changes nothing, apart from the stored timelines of this node.
    pub async fn view(&self) -> Result<View, String> {
        let found = vec![self.probe(0).await, self.probe(1).await];
        let (id, found) = if found.iter().all(Option::is_none) {
            (String::new(), found)
        } else {
            ours(&found, None, &self.timelines)?
        };
        let highest = found.iter().flatten().filter_map(|s| s.timeline).max();
        // Only asks: `status` may not be able to write.
        let answers = self.peers.tell(&id, 0).await;
        let own = self.timelines.learn(&id, Known::default());
        let own = own.map_err(|e| e.message)?.timeline;
        let told = answers
            .iter()
            .filter_map(|(_, a)| a.as_ref())
            .map(|a| a.timeline);
        let known = told.chain([own, highest.unwrap_or(0)]).max().unwrap_or(0);
        Ok(View {
            found,
            answers,
            known,
        })
    }

    /// Stores the promotion, and tells the others. `decided`: this node may use it without
    /// them. Gives whether more than half of the nodes have stored it.
    pub async fn announce(&self, found: &Found, decided: bool) -> Result<bool, String> {
        let timeline = found.timeline.ok_or("it is not the primary")?;
        let known = Known { timeline, decided };
        self.timelines
            .learn(&found.system, known)
            .map_err(|e| e.message)?;
        for _ in 0..5 {
            let answers = self.peers.tell(&found.system, timeline).await;
            if confirmed(timeline, &answers) {
                return Ok(true);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Ok(false)
    }

    /// As the role for the replication.
    pub async fn login(&self, server: usize) -> Result<PgConnection, String> {
        let options: PgConnectOptions = self.servers[server].options.clone();
        let options = options
            .username(ROLE)
            .password(&self.password)
            .database("postgres");
        let failed = |e: String| {
            format!(
                "{ROLE} cannot connect to {}: {e}",
                self.servers[server].address
            )
        };
        match tokio::time::timeout(CONNECTS_WITHIN, options.connect()).await {
            Ok(done) => done.map_err(|e| failed(e.to_string())),
            Err(_) => Err(failed("no answer".into())),
        }
    }

    /// Shows what is about to happen. `false`: not to be done.
    pub fn agreed(&self, plan: &[String]) -> Result<bool, String> {
        println!("This will:");
        for step in plan {
            println!("  - {step}");
        }
        if self.options.dry_run {
            println!("Nothing was changed.");
            return Ok(false);
        }
        if self.options.yes {
            return Ok(true);
        }
        if !std::io::stdin().is_terminal() {
            return Err("nobody can answer here: use --yes to go on without a question".into());
        }
        print!("Go on? [y/N] ");
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        let mut answer = String::new();
        let read = std::io::stdin().lock().read_line(&mut answer);
        read.map_err(|e| e.to_string())?;
        let yes = matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");
        if !yes {
            println!("Nothing was changed.");
        }
        Ok(yes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_depends_on_the_secret_and_is_not_the_secret() {
        let one = password("secret-1").unwrap();
        assert_eq!(one.len(), 64);
        assert!(one.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(one, password("secret-1").unwrap());
        assert_ne!(one, password("secret-2").unwrap());
    }

    #[test]
    fn hosts_of_peers() {
        assert_eq!(peer_host("a@10.0.0.1:7000").unwrap(), "10.0.0.1");
        assert_eq!(peer_host("a@https://n1.test:7000/").unwrap(), "n1.test");
        assert_eq!(peer_host("a@http://[fd00::1]:7").unwrap(), "[fd00::1]");
        assert!(peer_host("a").is_err());
    }
}
