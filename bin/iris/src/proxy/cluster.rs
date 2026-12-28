//! What the cluster knows about this node, for `iris proxy`.

use iris_config::Config;
use iris_core::proxy_route::RouteState;
use iris_core::repo::NewAuditEntry;
use iris_core::{AuditRepository, NodeRegistryRepository, OutboundRepository};
use iris_db::{PgAuditRepository, PgNodeRegistryRepository, PgOutboundRepository};
use iris_selftest::proxy;

use super::args::{env_file, Options};
use super::host::Host;

const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

pub struct Cluster {
    pub node_id: String,
    /// The endpoint that the other nodes use.
    pub endpoint: Option<String>,
    /// The sending addresses that belong to this node.
    pub ips: Vec<String>,
    pub others: Vec<String>,
    registry: PgNodeRegistryRepository,
    audit: PgAuditRepository,
}

fn config(host: &dyn Host, options: &Options) -> Result<Config, String> {
    // The secrets of the service are there, not in the configuration.
    if let Some(text) = host.read(&options.env_file)? {
        for (name, value) in env_file(&text) {
            if std::env::var_os(&name).is_none() {
                std::env::set_var(name, value);
            }
        }
    }
    if !host.exists(&options.config) {
        return Err(format!(
            "{} does not exist; on a host without Iris use --no-register",
            options.config
        ));
    }
    Config::load(Some(&options.config)).map_err(|e| e.message)
}

impl Cluster {
    pub async fn load(host: &dyn Host, options: &Options) -> Result<Self, String> {
        let cfg = config(host, options)?;
        if !cfg.cluster.enabled {
            return Err(
                "this Iris is not in a cluster, so no other node needs the proxy; to set \
                        it up anyway use --no-register"
                    .into(),
            );
        }
        let node_id = cfg.cluster.node_id.trim().to_string();
        let db = &cfg.data.database;
        let connect = iris_db::connect(&db.dsn, 1, 0, db.conn_max_lifetime);
        let pool = tokio::time::timeout(CONNECT_TIMEOUT, connect)
            .await
            .map_err(|_| "the database does not answer".to_string())?
            .map_err(|e| format!("no connection to the database: {}", e.message))?;
        let registry = PgNodeRegistryRepository::new(pool.clone());
        let nodes = registry.list().await.map_err(|e| e.message)?;
        let vmtas = PgOutboundRepository::new(pool.clone());
        let vmtas = vmtas.list_vmtas().await.map_err(|e| e.message)?;
        let (me, others): (Vec<_>, Vec<_>) = nodes.into_iter().partition(|n| n.node_id == node_id);
        let Some(me) = me.into_iter().next() else {
            return Err(format!(
                "the cluster does not know the node {node_id} yet; start Iris here first"
            ));
        };
        let mut ips: Vec<String> = vmtas
            .into_iter()
            .filter(|v| v.enabled && v.owner_node.as_ref() == Some(&node_id))
            .map(|v| v.ip_address)
            .collect();
        ips.sort();
        ips.dedup();
        Ok(Self {
            node_id,
            endpoint: me.proxy_endpoint,
            ips,
            others: others.into_iter().map(|n| n.node_id).collect(),
            registry,
            audit: PgAuditRepository::new(pool),
        })
    }

    /// Tells the other nodes. They take it within seconds, without Apply.
    pub async fn register(&self, endpoint: &str) -> Result<(), String> {
        self.registry
            .set_proxy_endpoint(&self.node_id, Some(endpoint))
            .await
            .map_err(|e| e.message)?;
        let entry = NewAuditEntry {
            actor_user_id: None,
            actor_email: Some("iris proxy install".into()),
            action: "cluster_node.proxy".into(),
            target_type: Some("cluster_node".into()),
            target_id: Some(self.node_id.clone()),
            success: true,
            detail: serde_json::json!({ "proxy_endpoint": endpoint }),
            request_id: None,
        };
        self.audit.record(entry).await.map_err(|e| e.message)
    }

    /// Prints whether the proxy can send from each address of this node.
    pub async fn check_addresses(&self, endpoint: &str) -> bool {
        if self.ips.is_empty() {
            println!("  - no VMTA has {} as its owner node", self.node_id);
        }
        let mut good = true;
        for ip in &self.ips {
            let answer = match ip.parse() {
                Ok(parsed) => proxy::check(endpoint, parsed).await,
                Err(_) => continue,
            };
            let works = answer.state == RouteState::Works;
            good &= works;
            println!(
                "  {} {ip}: {}",
                if works { "✓" } else { "✗" },
                answer.detail
            );
        }
        good
    }
}
