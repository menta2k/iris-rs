//! `iris database`: copies of the database, and the switch to them (specs 032 and 033). And the
//! connection of Iris itself, which follows the switch.

mod args;
mod auto;
mod automatic;
mod context;
mod copy;
mod files;
mod postgres;
mod setup;
mod signals;
mod switch;
mod units;

use std::sync::Arc;

use iris_cluster::database::{DatabasePeers, Timelines};
use iris_cluster::raft::NodePeers;
use iris_cluster::RaftNode;
use iris_config::database::parse_host;
use iris_config::Config;
use iris_core::database_state::DatabaseState;
use iris_core::DomainError;
use iris_db::follow::{self, Follower, Host as Server, Limits};
use sqlx::PgPool;
use tokio::sync::watch;

use crate::host::{Host, Machine};
use args::{Action, USAGE};
use context::Context;

fn servers(cfg: &Config) -> Result<Vec<Server>, DomainError> {
    let db = &cfg.data.database;
    let hosts = db.hosts.iter().map(|h| parse_host(h));
    follow::servers(&db.dsn, &hosts.collect::<Result<Vec<_>, _>>()?)
}

/// The service runs in `/`, a command anywhere.
fn data_folder(cfg: &Config) -> std::path::PathBuf {
    std::path::Path::new("/").join(cfg.cluster.resolved_data_dir())
}

/// The pool of Iris. With several servers it waits for the primary, and follows it from then on.
pub async fn open(
    cfg: &Config,
    node: Option<&RaftNode>,
) -> anyhow::Result<(PgPool, watch::Receiver<DatabaseState>)> {
    let db = &cfg.data.database;
    let servers = servers(cfg)?;
    if let [only] = &servers[..] {
        let options = only.options.clone();
        let pool =
            iris_db::connect_to(options, db.max_conns, db.min_conns, db.conn_max_lifetime).await?;
        return Ok((pool, watch::channel(DatabaseState::default()).1));
    }
    let timelines = match node {
        Some(node) => node.timelines(),
        None => Arc::new(Timelines::open(&cfg.cluster.resolved_data_dir())?),
    };
    let peers = match node {
        Some(_) => Some(Arc::new(NodePeers::new(&cfg.cluster)?) as Arc<dyn DatabasePeers>),
        None => None,
    };
    let limits = Limits {
        max: db.max_conns,
        min: db.min_conns,
        lifetime: db.conn_max_lifetime,
    };
    let three = servers.len() > 2;
    let follower = Follower::new(servers, timelines, peers.clone(), limits)
        .with_decisions(node.map(RaftNode::decisions));
    let (pool, state) = (follower.pool(), follower.state());
    // Before the primary is there: this node may be the one that has to make one.
    if let (true, Some(node), Some(peers)) = (three, node, peers) {
        automatic::start(cfg, node, peers, &pool, &state);
    }
    follower.start().await;
    Ok((pool, state))
}

/// For commands beside Iris: the primary as it is now.
pub async fn connect(cfg: &Config, max: u32, min: u32) -> Result<PgPool, DomainError> {
    let servers = servers(cfg)?;
    let lifetime = cfg.data.database.conn_max_lifetime;
    if let [only] = &servers[..] {
        return iris_db::connect_to(only.options.clone(), max, min, lifetime).await;
    }
    let timelines = Arc::new(Timelines::open(&data_folder(cfg))?);
    let mut peers = None;
    if cfg.cluster.enabled {
        peers = Some(Arc::new(NodePeers::new(&cfg.cluster)?) as Arc<dyn DatabasePeers>);
    }
    let limits = Limits { max, min, lifetime };
    let mut follower = Follower::new(servers, timelines, peers, limits);
    match follower.step().await {
        None => Ok(follower.pool()),
        Some(problem) => Err(DomainError::dependency(problem)),
    }
}

/// Iris waits at the other end of the standard input, see `units`.
fn tell_iris(done: &Result<bool, String>) {
    use std::io::Write;
    use std::os::fd::AsFd;
    let answer = match done {
        Ok(_) => "ok",
        Err(problem) => problem.as_str(),
    };
    if let Ok(end) = std::io::stdin().as_fd().try_clone_to_owned() {
        // Without Iris, the message is only shown.
        let _ = writeln!(std::fs::File::from(end), "{answer}");
    }
}

/// Runs `iris database …` and gives the exit code. `None` if it is another command.
pub async fn command() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("database") {
        if args.iter().any(|a| a == "database") {
            // Otherwise Iris itself would start.
            eprintln!("`database` must come first: iris database status --config FILE");
            return Some(2);
        }
        return None;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Some(0);
    }
    let options = match args::parse(&args[1..]) {
        Ok(options) => options,
        Err(problem) => {
            eprintln!("{problem}\n\n{USAGE}");
            return Some(2);
        }
    };
    let host = Machine;
    if options.action != Action::Status && !host.is_root() {
        eprintln!("this needs root: use sudo");
        return Some(1);
    }
    let action = options.action;
    let done = async {
        let context = Context::load(&host, options).await;
        let context = context.map_err(|problem| {
            if action != Action::Repair {
                return problem;
            }
            // Iris gets the answer, and could learn from it what only root can read.
            eprintln!("✗ {problem}");
            "the configuration in /etc/iris-database cannot be used: see the journal of \
             iris-database-repair"
                .into()
        })?;
        match action {
            Action::Status => switch::status(&context).await,
            Action::Prepare => setup::prepare(&context).await,
            Action::Standby | Action::Rejoin => copy::copy(&context).await,
            Action::Repair => copy::repair(&context).await,
            Action::AutoOn => auto::on(&context).await,
            Action::AutoOff => auto::off(&context).await,
            Action::Promote => switch::promote(&context).await,
            Action::Switchover => switch::switchover(&context).await,
        }
    };
    let done = done.await;
    if action == Action::Repair {
        tell_iris(&done);
    }
    Some(match done {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(problem) => {
            eprintln!("✗ {problem}");
            1
        }
    })
}
