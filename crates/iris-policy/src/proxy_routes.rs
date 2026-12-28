//! Which way each node sends from each address, and whether that works (spec 021).

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use iris_core::entity::{ClusterNode, Vmta};
use iris_core::proxy_route::{RouteReport, RouteState};
use iris_core::{ConfigSnapshot, DomainError, DomainResult};
use serde::Serialize;

use crate::node_identity::{decode_snapshot, node_identity, peer_proxies};

/// The VMTAs of the applied configuration, which is JSON; `None` if there is none.
///
/// # Errors
/// If it cannot be read.
pub fn applied_vmtas(applied: &str, nodes: &[ClusterNode]) -> DomainResult<Option<Vec<Vmta>>> {
    if matches!(applied.trim(), "" | "{}") {
        return Ok(None);
    }
    let snapshot: ConfigSnapshot = match nodes.first() {
        Some(node) => decode_snapshot(applied, node, nodes)?,
        None => serde_json::from_str(applied)
            .map_err(|e| DomainError::internal(format!("decode snapshot: {e}")))?,
    };
    Ok(Some(snapshot.vmtas))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Via {
    /// The node uses the address itself.
    Direct,
    Proxy(String),
    /// It needs the proxy of the owner, which has none.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Route {
    pub ip: String,
    /// The node that has the address. Not set if the VMTA names a proxy that is used
    /// instead of that of the owner.
    pub owner: Option<String>,
    pub via: Via,
}

/// The routes of a node in the policy that it gets. Outside a cluster, `nodes` is empty,
/// and only addresses with a proxy of their own count.
#[must_use]
pub fn routes(me: &str, nodes: &[ClusterNode], vmtas: &[Vmta]) -> Vec<Route> {
    let snapshot = ConfigSnapshot {
        // The policy also takes the owners of disabled ones into account.
        vmtas: vmtas.to_vec(),
        ..ConfigSnapshot::default()
    };
    let identity = nodes
        .iter()
        .find(|n| n.node_id == me)
        .map(|n| node_identity(n, &snapshot, &peer_proxies(nodes, me)));
    let route = |v: &Vmta| {
        let configured = v.proxy_server.clone().filter(|p| !p.is_empty());
        let owner = v.owner_node.clone();
        let mine = identity.as_ref().is_some_and(|i| i.owns_ip(&v.ip_address));
        let of_owner = identity
            .as_ref()
            .and_then(|i| i.egress_owner_map.get(&v.ip_address).cloned());
        let (owner, via) = match (mine, of_owner, configured) {
            (true, ..) => (owner, Via::Direct),
            (_, Some(proxy), _) => (owner, Via::Proxy(proxy)),
            (_, None, Some(proxy)) => (None, Via::Proxy(proxy)),
            _ if identity.is_some() && owner.is_some() => (owner, Via::Missing),
            _ => (owner, Via::Direct),
        };
        Route {
            ip: v.ip_address.clone(),
            owner,
            via,
        }
    };
    let mut found: Vec<Route> = snapshot
        .vmtas
        .iter()
        .filter(|v| v.enabled)
        .map(route)
        .filter(|r| !nodes.is_empty() || r.via != Via::Direct)
        .collect();
    found.sort();
    found.dedup();
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Ok,
    Warning,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteStatus {
    pub node_id: String,
    pub ip: String,
    pub owner_node: Option<String>,
    pub endpoint: Option<String>,
    pub state: RouteState,
    pub level: Level,
    pub detail: String,
    pub checked_at: Option<DateTime<Utc>>,
}

/// Why nothing can be sent this way, if the owner has no proxy.
#[must_use]
pub fn no_proxy(owner: Option<&str>, nodes: &[ClusterNode]) -> String {
    let owner = owner.unwrap_or_default();
    if nodes.iter().any(|n| n.node_id == owner) {
        format!("{owner} has no proxy endpoint")
    } else {
        format!("{owner} is not a node of this cluster")
    }
}

fn level(state: RouteState, endpoint: Option<&str>) -> Level {
    match state {
        RouteState::Works => Level::Ok,
        RouteState::Unknown => Level::Unknown,
        // Iris may run in another container than KumoMTA, which has the addresses.
        RouteState::AddressMissing if endpoint.is_none() => Level::Warning,
        _ => Level::Failed,
    }
}

/// All routes of all nodes with what the nodes reported. `single` is the name of the
/// node outside a cluster.
#[must_use]
pub fn statuses(
    single: &str,
    nodes: &[ClusterNode],
    vmtas: &[Vmta],
    reports: &[RouteReport],
) -> Vec<RouteStatus> {
    let reports: HashMap<_, _> = reports
        .iter()
        .map(|r| {
            let c = &r.check;
            let key = (r.node_id.as_str(), c.ip.as_str(), c.endpoint.as_deref());
            (key, r)
        })
        .collect();
    let names: Vec<&str> = if nodes.is_empty() {
        vec![single]
    } else {
        nodes.iter().map(|n| n.node_id.as_str()).collect()
    };
    let mut found = vec![];
    for node in names {
        for route in routes(node, nodes, vmtas) {
            let endpoint = match &route.via {
                Via::Proxy(p) => Some(p.clone()),
                Via::Direct | Via::Missing => None,
            };
            let report = reports.get(&(node, route.ip.as_str(), endpoint.as_deref()));
            let fresh = report.filter(|r| r.fresh);
            let (state, detail) = match (&route.via, fresh, report) {
                (Via::Missing, ..) => {
                    (RouteState::NoProxy, no_proxy(route.owner.as_deref(), nodes))
                }
                // From before the owner changed.
                (_, Some(r), _) if r.check.state == RouteState::NoProxy => {
                    (RouteState::Unknown, "not checked yet".into())
                }
                (_, Some(r), _) => (r.check.state, r.check.detail.clone()),
                (_, None, Some(_)) => (
                    RouteState::Unknown,
                    format!("{node} has stopped reporting its routes"),
                ),
                (_, None, None) => (
                    RouteState::Unknown,
                    format!("{node} has not checked this route yet"),
                ),
            };
            found.push(RouteStatus {
                node_id: node.to_string(),
                ip: route.ip.clone(),
                owner_node: route.owner,
                level: level(state, endpoint.as_deref()),
                checked_at: fresh.map(|r| r.checked_at),
                endpoint,
                state,
                detail,
            });
        }
    }
    found
}

/// Routes with the same result, told once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteGroup<'a> {
    pub first: &'a RouteStatus,
    pub ips: Vec<&'a str>,
}

#[must_use]
pub fn grouped(statuses: &[RouteStatus]) -> Vec<RouteGroup<'_>> {
    let mut groups: BTreeMap<_, RouteGroup<'_>> = BTreeMap::new();
    for s in statuses {
        let key = (&s.node_id, &s.owner_node, &s.endpoint, s.state, &s.detail);
        let group = groups.entry(key).or_insert_with(|| RouteGroup {
            first: s,
            ips: vec![],
        });
        group.ips.push(&s.ip);
    }
    groups.into_values().collect()
}

/// What to do about it.
#[must_use]
pub fn advice(s: &RouteStatus) -> String {
    let owner = s.owner_node.as_deref().unwrap_or("the proxy's host");
    match s.state {
        RouteState::Works => String::new(),
        RouteState::NoProxy => format!(
            "Run `sudo iris proxy install` on {owner}, or choose another owner node for these VMTAs."
        ),
        RouteState::Unreachable if s.owner_node.is_none() => format!(
            "The VMTA names this proxy. Start it, and let {} through the firewall.",
            s.node_id
        ),
        RouteState::Unreachable => format!(
            "Run `sudo iris proxy status` on {owner}. If the proxy runs there, let {} through the firewall.",
            s.node_id
        ),
        RouteState::NotAProxy if s.owner_node.is_none() => {
            "Something else answers there. Correct the proxy server of the VMTA.".into()
        }
        RouteState::NotAProxy => "Something else answers there. Correct the proxy endpoint under \
             Operations → Cluster Health."
            .into(),
        RouteState::LoginRequired => "KumoMTA has no login for it. Use a proxy without a login, \
             and limit access with the firewall."
            .into(),
        RouteState::AddressMissing if s.endpoint.is_none() => format!(
            "Add the address to a network interface of {}, or set the owner node of the VMTA. If \
             Iris runs in another container than KumoMTA, this check does not apply.",
            s.node_id
        ),
        RouteState::AddressMissing => format!(
            "Add the address to a network interface of {owner}, or correct the owner node of the VMTA."
        ),
        RouteState::Unknown => format!(
            "Check that Iris runs on {} and look at the worker `proxy_routes` under Workers.",
            s.node_id
        ),
    }
}

/// The failing routes in a sentence each.
#[must_use]
pub fn problems(statuses: &[RouteStatus]) -> Vec<String> {
    grouped(statuses)
        .into_iter()
        .filter(|g| g.first.level == Level::Failed)
        .map(|g| {
            let s = g.first;
            format!(
                "{} cannot send from {}: {}. {}",
                s.node_id,
                short_list(&g.ips),
                s.detail,
                advice(s)
            )
        })
        .collect()
}

/// The first few, and how many more.
#[must_use]
pub fn short_list(ips: &[&str]) -> String {
    const SHOWN: usize = 5;
    let shown = ips[..ips.len().min(SHOWN)].join(", ");
    match ips.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}
