//! What makes one node's policy differ from another's: listener scope, egress
//! ownership and proxies. Used when a node adopts a configuration, and to tell which
//! nodes a change affects before it is applied (spec 011 US4).

use std::collections::BTreeMap;

use iris_core::entity::{ClusterNode, Vmta};
use iris_core::{ConfigSnapshot, DomainError, DomainResult, NodeIdentity, RenderedPolicy};
use serde::Serialize;

use crate::render::render_for_node;

/// Every *other* node's kumo-proxy address, keyed by node id.
#[must_use]
pub fn peer_proxies(nodes: &[ClusterNode], me: &str) -> BTreeMap<String, String> {
    nodes
        .iter()
        .filter(|n| n.node_id != me)
        .filter_map(|n| Some((n.node_id.clone(), n.proxy_endpoint.clone()?)))
        .collect()
}

/// Whether a stored snapshot says which node its entries belong to (since v0.4.0).
#[must_use]
pub fn has_node_scope(raw: &serde_json::Value) -> bool {
    // v0.4.0 wrote the scope keys but not the `node_scoped` marker.
    let has_key = |list: &str, key: &str| {
        raw[list]
            .as_array()
            .is_some_and(|items| items.iter().any(|i| i.get(key).is_some()))
    };
    raw["node_scoped"] == true || has_key("listeners", "node_id") || has_key("vmtas", "owner_node")
}

/// Decode a published snapshot for this node.
///
/// A node re-adopts the published snapshot on every restart, including one that a
/// <= v0.3.0 leader published before an upgrade. Those carry no per-node scope, so
/// resolve it from the registry exactly as that version did: the node's listeners
/// are its registry listeners, and egress ownership is each node's
/// `owned_egress_ips`. Without this, an upgrade restart would drop them.
///
/// # Errors
/// If `json` is not a snapshot.
pub fn decode_snapshot(
    json: &str,
    me: &ClusterNode,
    nodes: &[ClusterNode],
) -> DomainResult<ConfigSnapshot> {
    let decode_err = |e| DomainError::internal(format!("decode snapshot: {e}"));
    let raw: serde_json::Value = serde_json::from_str(json).map_err(decode_err)?;
    let scoped = has_node_scope(&raw);
    let snapshot: ConfigSnapshot = serde_json::from_value(raw).map_err(decode_err)?;
    if scoped {
        return Ok(snapshot);
    }

    // Own IPs take precedence over a peer's conflicting claim, as before.
    let owner_of = |ip: &String| {
        std::iter::once(me)
            .chain(nodes)
            .find(|n| n.owned_egress_ips.contains(ip))
            .map(|n| n.node_id.clone())
    };
    let vmtas = snapshot
        .vmtas
        .into_iter()
        .map(|v| Vmta {
            owner_node: owner_of(&v.ip_address),
            ..v
        })
        .collect();
    Ok(ConfigSnapshot {
        listeners: me.listeners.clone(),
        vmtas,
        ..snapshot
    })
}

/// Build a node's render identity (spec 008 consolidation): its own node
/// facts (hostname/spool from the registry) plus egress ownership *derived
/// from the shared snapshot's VMTAs* — a VMTA whose `owner_node` is this node
/// is bound directly; one owned by another node hops that node's kumo-proxy
/// (its `proxy_endpoint` from the registry). Listeners are no longer part of
/// node identity — they live in the snapshot and are filtered per node at
/// render time.
#[must_use]
pub fn node_identity(
    me: &ClusterNode,
    snapshot: &ConfigSnapshot,
    proxies: &BTreeMap<String, String>,
) -> NodeIdentity {
    let mut owned_egress_ips = Vec::new();
    let mut egress_owner_map = BTreeMap::new();
    for v in &snapshot.vmtas {
        let Some(owner) = &v.owner_node else {
            continue;
        };
        if owner == &me.node_id {
            owned_egress_ips.push(v.ip_address.clone());
        } else if let Some(proxy) = proxies.get(owner) {
            egress_owner_map.insert(v.ip_address.clone(), proxy.clone());
        }
    }
    NodeIdentity {
        node_id: me.node_id.clone(),
        hostname: me.hostname.clone(),
        spool_data_path: me.spool_data_path.clone(),
        spool_meta_path: me.spool_meta_path.clone(),
        owned_egress_ips,
        egress_owner_map,
        maintenance: me.maintenance.is_some(),
    }
}

/// What applying a configuration does to one node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeEffect {
    pub node_id: String,
    pub changed: bool,
    pub restart_required: bool,
}

/// Renders both configurations for every node. `active` is the published snapshot, or
/// empty if there is none.
///
/// # Errors
/// If a snapshot cannot be read or rendered.
pub fn node_effects(
    active: &str,
    pending: &ConfigSnapshot,
    nodes: &[ClusterNode],
) -> DomainResult<Vec<NodeEffect>> {
    let published = !matches!(active.trim(), "" | "{}");
    nodes
        .iter()
        .map(|node| {
            let proxies = peer_proxies(nodes, &node.node_id);
            let render = |snapshot: &ConfigSnapshot| -> DomainResult<RenderedPolicy> {
                render_for_node(snapshot, &node_identity(node, snapshot, &proxies))
            };
            let new = render(pending)?;
            let old = if published {
                Some(render(&decode_snapshot(active, node, nodes)?)?)
            } else {
                None
            };
            let differs =
                |of: fn(&RenderedPolicy) -> &String| old.as_ref().map(of) != Some(of(&new));
            Ok(NodeEffect {
                node_id: node.node_id.clone(),
                changed: differs(|p| &p.checksum),
                restart_required: differs(|p| &p.init_checksum),
            })
        })
        .collect()
}
