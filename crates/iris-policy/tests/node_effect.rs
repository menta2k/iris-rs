//! Spec 011 US4: which nodes a change affects.

mod support;

use std::time::Instant;

use iris_core::entity::ClusterNode;
use iris_core::{stored_snapshot, ConfigSnapshot};
use iris_policy::{diff, node_effects};
use support::{group, listener, rule, vmta};

fn node(id: &str) -> ClusterNode {
    ClusterNode {
        node_id: id.into(),
        status: "active".into(),
        listeners: vec![],
        hostname: format!("{id}.example.com"),
        spool_data_path: "/data".into(),
        spool_meta_path: "/meta".into(),
        owned_egress_ips: vec![],
        proxy_endpoint: Some(format!("{id}.example.com:5000")),
        adopted_epoch: 1,
        adopted_checksum: String::new(),
        policy_format_supported: 1,
        last_seen: chrono::Utc::now(),
        maintenance: None,
    }
}

fn cluster() -> (ConfigSnapshot, Vec<ClusterNode>) {
    let mut v = vmta("a", "10.0.0.1");
    v.owner_node = Some("n1".into());
    let snapshot = ConfigSnapshot {
        listeners: vec![listener("l1", Some("n1")), listener("l2", Some("n2"))],
        vmta_groups: vec![group("pool", &[&v])],
        vmtas: vec![v],
        routing_rules: vec![rule(1, "pool")],
        node_scoped: true,
        ..Default::default()
    };
    (snapshot, vec![node("n1"), node("n2"), node("n3")])
}

/// `(changed, restart_required)` by node.
fn effects(old: &ConfigSnapshot, new: &ConfigSnapshot, nodes: &[ClusterNode]) -> Vec<(bool, bool)> {
    let active = serde_json::to_string(old).unwrap();
    node_effects(&active, new, nodes)
        .unwrap()
        .iter()
        .map(|e| (e.changed, e.restart_required))
        .collect()
}

#[test]
fn a_listener_of_one_node_affects_only_that_node() {
    let (old, nodes) = cluster();
    assert_eq!(effects(&old, &old, &nodes), [(false, false); 3]);
    let mut new = old.clone();
    new.listeners[1].port = 2525;
    assert_eq!(
        effects(&old, &new, &nodes),
        [(false, false), (true, true), (false, false)]
    );
    let mut new = old.clone();
    new.listeners[1].node_id = Some("n3".into());
    assert_eq!(
        effects(&old, &new, &nodes),
        [(false, false), (true, true), (true, true)]
    );
}

/// The others reach it through the owner's proxy, so theirs changes too.
#[test]
fn a_new_owner_affects_the_owners_and_their_peers() {
    let (old, nodes) = cluster();
    let mut new = old.clone();
    new.vmtas[0].owner_node = Some("n2".into());
    assert_eq!(effects(&old, &new, &nodes), [(true, false); 3]);
}

#[test]
fn without_a_published_configuration_every_node_changes() {
    let (new, nodes) = cluster();
    for nothing in ["", "{}"] {
        let e = node_effects(nothing, &new, &nodes).unwrap();
        assert!(e.iter().all(|e| e.changed && e.restart_required));
    }
    assert!(node_effects("", &new, &[]).unwrap().is_empty());
}

/// Run with `--release --ignored`: the preview must stay below 2 seconds.
#[test]
#[ignore = "measures time"]
fn a_large_cluster_is_previewed_quickly() {
    let nodes: Vec<_> = (0..10).map(|i| node(&format!("n{i}"))).collect();
    let vmtas: Vec<_> = (0..300)
        .map(|i| {
            let mut v = vmta(
                &format!("v{i:03}"),
                &format!("10.0.{}.{}", i / 250, i % 250),
            );
            v.owner_node = Some(format!("n{}", i % 10));
            v
        })
        .collect();
    let old = ConfigSnapshot {
        listeners: (0..50)
            .map(|i| listener(&format!("l{i}"), Some(&format!("n{}", i % 10))))
            .collect(),
        vmta_groups: vmtas
            .chunks(6)
            .map(|c| group(&c[0].name, &c.iter().collect::<Vec<_>>()))
            .collect(),
        routing_rules: (0..100).map(|i| rule(i, "v000")).collect(),
        vmtas,
        node_scoped: true,
        ..Default::default()
    };
    let mut new = old.clone();
    new.vmtas.iter_mut().for_each(|v| v.ehlo_domain.push('x'));
    let active = serde_json::to_string(&old).unwrap();
    let start = Instant::now();
    let effects = node_effects(&active, &new, &nodes).unwrap();
    let changes = diff(
        &stored_snapshot(&old).unwrap(),
        &stored_snapshot(&new).unwrap(),
    );
    let took = start.elapsed();
    println!("500 entries, 10 nodes: {took:?}");
    assert_eq!((effects.len(), changes.len()), (10, 300));
    assert!(took.as_secs_f64() < 2.0, "{took:?}");
}
