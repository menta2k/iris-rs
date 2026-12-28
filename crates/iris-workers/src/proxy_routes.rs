//! Runs on every node (spec 021): finds out whether this node can send from each address,
//! directly or through the proxy of the node that has it. It checks the applied configuration
//! and the one that waits for Apply.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::join_all;
use iris_core::proxy_route::{ProxyRouteRepository, RouteCheck, RouteState};
use iris_core::{ConfigStateRepository, DomainResult, NodeRegistryRepository, OutboundRepository};
use iris_policy::proxy_routes::{applied_vmtas, no_proxy, routes, Route, Via};
use iris_selftest::proxy::{answers, check, is_local, Answer};

use crate::Job;

const EVERY: Duration = Duration::from_secs(60);
/// Addresses that one proxy is asked about at the same time.
const AT_ONCE: usize = 8;

pub struct ProxyRoutesJob {
    node_id: String,
    vmtas: Arc<dyn OutboundRepository>,
    applied: Arc<dyn ConfigStateRepository>,
    /// Only in a cluster.
    nodes: Option<Arc<dyn NodeRegistryRepository>>,
    repo: Arc<dyn ProxyRouteRepository>,
}

impl std::fmt::Debug for ProxyRoutesJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyRoutesJob")
            .field("node_id", &self.node_id)
            .finish_non_exhaustive()
    }
}

fn result(route: &Route, endpoint: Option<&str>, found: Answer) -> RouteCheck {
    RouteCheck {
        ip: route.ip.clone(),
        owner_node: route.owner.clone(),
        endpoint: endpoint.map(Into::into),
        state: found.state,
        detail: found.detail,
        in_use: false,
    }
}

/// What a report is about.
fn key(route: &Route) -> (&str, Option<&str>) {
    let endpoint = match &route.via {
        Via::Proxy(endpoint) => Some(endpoint.as_str()),
        Via::Direct | Via::Missing => None,
    };
    (&route.ip, endpoint)
}

fn with_ip(route: &Route) -> Result<IpAddr, Answer> {
    route.ip.parse().map_err(|_| Answer {
        state: RouteState::Unknown,
        detail: "it is not an IP address".into(),
    })
}

/// A proxy that is off is asked once, not once per address.
async fn through(endpoint: &str, routes: &[Route]) -> Vec<RouteCheck> {
    let greeting = answers(endpoint).await;
    if greeting.state != RouteState::Works {
        let all = routes.iter();
        return all
            .map(|r| result(r, Some(endpoint), greeting.clone()))
            .collect();
    }
    let mut found = vec![];
    for some in routes.chunks(AT_ONCE) {
        let asked = some.iter().map(|r| async move {
            let answer = match with_ip(r) {
                Ok(ip) => check(endpoint, ip).await,
                Err(problem) => problem,
            };
            result(r, Some(endpoint), answer)
        });
        found.extend(join_all(asked).await);
    }
    found
}

impl ProxyRoutesJob {
    #[must_use]
    pub fn new(
        node_id: String,
        vmtas: Arc<dyn OutboundRepository>,
        applied: Arc<dyn ConfigStateRepository>,
        nodes: Option<Arc<dyn NodeRegistryRepository>>,
        repo: Arc<dyn ProxyRouteRepository>,
    ) -> Self {
        Self {
            node_id,
            vmtas,
            applied,
            nodes,
            repo,
        }
    }
}

#[async_trait]
impl Job for ProxyRoutesJob {
    fn name(&self) -> String {
        "proxy_routes".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    /// Fails only if the database does. Routes that do not work are the result.
    async fn tick(&self) -> DomainResult<()> {
        let nodes = match &self.nodes {
            Some(registry) => registry.list().await?,
            None => vec![],
        };
        if self.nodes.is_some() && !nodes.iter().any(|n| n.node_id == self.node_id) {
            // Not registered yet.
            return Ok(());
        }
        let in_use = applied_vmtas(&self.applied.get().await?.snapshot, &nodes)?;
        let in_use = routes(&self.node_id, &nodes, &in_use.unwrap_or_default());
        let pending = routes(&self.node_id, &nodes, &self.vmtas.list_vmtas().await?);
        let used: BTreeSet<_> = in_use.iter().map(key).collect();
        let pending = pending.iter().filter(|r| !used.contains(&key(r)));
        let mut found = vec![];
        let mut proxies: BTreeMap<String, Vec<Route>> = BTreeMap::new();
        for route in in_use.iter().chain(pending).cloned() {
            match &route.via {
                Via::Proxy(endpoint) => proxies.entry(endpoint.clone()).or_default().push(route),
                Via::Direct => {
                    let answer = with_ip(&route).map_or_else(|e| e, is_local);
                    found.push(result(&route, None, answer));
                }
                Via::Missing => {
                    let answer = Answer {
                        state: RouteState::NoProxy,
                        detail: no_proxy(route.owner.as_deref(), &nodes),
                    };
                    found.push(result(&route, None, answer));
                }
            }
        }
        let asked = proxies.iter().map(|(endpoint, r)| through(endpoint, r));
        found.extend(join_all(asked).await.into_iter().flatten());
        let found: Vec<_> = found
            .into_iter()
            .map(|c| RouteCheck {
                in_use: used.contains(&(c.ip.as_str(), c.endpoint.as_deref())),
                ..c
            })
            .collect();
        self.repo.report(&self.node_id, &found).await
    }
}
