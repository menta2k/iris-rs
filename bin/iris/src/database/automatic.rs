//! The parts of the automatic switch that run inside Iris (spec 033).

use std::sync::Arc;
use std::time::Duration;

use iris_cluster::database::DatabasePeers;
use iris_cluster::RaftNode;
use iris_config::Config;
use iris_core::database_state::DatabaseState;
use iris_db::switch::{Leader, One, Parts, Repairer, Servers};
use sqlx::PgPool;
use tokio::sync::watch;

use super::context::{password, peer_host, resolve};
use crate::host::{Host, Machine};

/// After a mistake that ends one of them.
const AGAIN_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone)]
struct Watched {
    cfg: Config,
    node: RaftNode,
    peers: Arc<dyn DatabasePeers>,
    pool: PgPool,
    state: watch::Receiver<DatabaseState>,
}

impl Watched {
    async fn run(self) -> Result<(), String> {
        let cfg = &self.cfg;
        let hosts = super::servers(cfg).map_err(|e| e.message)?;
        let password = password(&cfg.cluster.secret)?;
        let mut all = vec![];
        for host in &hosts {
            let ip = resolve(host.options.get_host()).await?;
            all.push(One::new(host, ip, &password));
        }
        let mut nodes = vec![None; all.len()];
        for peer in &cfg.cluster.peers {
            let ip = resolve(&peer_host(peer)?).await?;
            let name = peer.split('@').next().unwrap_or_default().trim();
            if let Some(i) = all.iter().position(|s| s.ip == ip) {
                nodes[i] = Some(name.to_string());
            }
        }
        let own = cfg.cluster.node_id.trim().to_string();
        let local: Vec<_> = Machine.addresses().into_iter().map(|(_, ip)| ip).collect();
        let here = all.iter().position(|s| local.contains(&s.ip));
        let servers = Servers(all);
        let decisions = self.node.decisions();
        let leader = Leader::new(Parts {
            servers: servers.clone(),
            nodes,
            decisions: decisions.clone(),
            leadership: self.node.leadership(),
            peers: self.peers,
            timelines: self.node.timelines(),
            pool: self.pool.clone(),
        });
        let repair = async {
            match here {
                Some(here) => {
                    Repairer {
                        servers,
                        here,
                        node_id: own,
                        decisions,
                        state: self.state,
                        pool: self.pool,
                    }
                    .run()
                    .await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::join!(leader.run(), repair);
        Ok(())
    }
}

/// Runs them for as long as Iris runs.
pub fn start(
    cfg: &Config,
    node: &RaftNode,
    peers: Arc<dyn DatabasePeers>,
    pool: &PgPool,
    state: &watch::Receiver<DatabaseState>,
) {
    let watched = Watched {
        cfg: cfg.clone(),
        node: node.clone(),
        peers,
        pool: pool.clone(),
        state: state.clone(),
    };
    tokio::spawn(async move {
        loop {
            match tokio::spawn(watched.clone().run()).await {
                Ok(Ok(())) => {}
                Ok(Err(problem)) => tracing::error!("the automatic switch waits: {problem}"),
                Err(e) => tracing::error!("the automatic switch has stopped: {e}"),
            }
            tokio::time::sleep(AGAIN_AFTER).await;
        }
    });
}
