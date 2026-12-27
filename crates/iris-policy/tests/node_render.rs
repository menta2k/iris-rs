//! T017/T021 (spec 003) + spec 008 consolidation — node-parameterized rendering.
//! The shared snapshot is identical, but each node renders the all-nodes
//! listeners plus the ones scoped to itself (`Listener.node_id`), and a
//! node-relative egress: an IP it owns binds directly (`source_address`); an IP
//! owned by another node is emitted through that owner's SOCKS5 proxy.

use std::collections::BTreeMap;

use iris_core::entity::{Listener, Vmta};
use iris_core::{ConfigSnapshot, NodeIdentity};
use iris_policy::render_for_node;
use uuid::Uuid;

fn vmta(name: &str, ip: &str) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.egress.test"),
        tls_mode: "Opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: None,
        enabled: true,
    }
}

fn listener(name: &str, bind: &str, hostname: &str, node_id: Option<&str>) -> Listener {
    Listener {
        id: Uuid::new_v4(),
        name: name.into(),
        kind: "inbound-mx".into(),
        bind: bind.into(),
        port: 2525,
        hostname: hostname.into(),
        relay_allowlist: vec![],
        tls_enabled: false,
        tls_cert_path: String::new(),
        tls_key_path: String::new(),
        require_auth: false,
        max_message_size: 0,
        allowed_from_domains: vec![],
        node_id: node_id.map(str::to_string),
        enabled: true,
    }
}

/// Two egress IPs: 203.0.113.5 owned by iris-1, 203.0.113.6 owned by iris-2
/// (whose proxy is 10.70.0.32:5000). Listeners are scoped per node. The shared
/// snapshot is identical on both.
fn shared_snapshot() -> ConfigSnapshot {
    ConfigSnapshot {
        vmtas: vec![vmta("v-a", "203.0.113.5"), vmta("v-b", "203.0.113.6")],
        listeners: vec![
            listener("mx1", "10.70.0.31", "mta1.example.com", Some("iris-1")),
            listener("mx2", "10.70.0.32", "mta2.example.com", Some("iris-2")),
        ],
        ..Default::default()
    }
}

fn node_1() -> NodeIdentity {
    let mut owner_map = BTreeMap::new();
    owner_map.insert("203.0.113.6".to_string(), "10.70.0.32:5000".to_string());
    NodeIdentity {
        node_id: "iris-1".into(),
        hostname: "mta1.example.com".into(),
        spool_data_path: "/var/spool/kumomta/data".into(),
        spool_meta_path: "/var/spool/kumomta/meta".into(),
        owned_egress_ips: vec!["203.0.113.5".into()],
        egress_owner_map: owner_map,
        maintenance: false,
    }
}

#[test]
fn node_binds_only_its_own_scoped_listeners() {
    let content = render_for_node(&shared_snapshot(), &node_1())
        .unwrap()
        .content;
    assert!(
        content.contains("listen = '10.70.0.31:2525'"),
        "node must bind its own scoped listener:\n{content}"
    );
    assert!(
        !content.contains("listen = '10.70.0.32:2525'"),
        "node must NOT bind another node's scoped listener:\n{content}"
    );
}

#[test]
fn owned_ip_binds_directly_other_ip_proxies_to_owner() {
    let r = render_for_node(&shared_snapshot(), &node_1()).unwrap();
    assert!(r.is_valid(), "must lint clean: {:?}", r.lint_issues);
    let content = r.content;
    // Owned IP → direct bind, no proxy.
    assert!(
        content.contains("source_address = '203.0.113.5'"),
        "owned IP binds directly:\n{content}"
    );
    // Non-owned IP → SOCKS5 through the owner node's proxy.
    assert!(
        content.contains("socks5_proxy_server = '10.70.0.32:5000'")
            && content.contains("socks5_proxy_source_address = '203.0.113.6'"),
        "non-owned IP proxies to its owner:\n{content}"
    );
}

#[test]
fn maintenance_only_adds_a_refusal_after_the_policy() {
    let usual = render_for_node(&shared_snapshot(), &node_1()).unwrap();
    let maintenance = NodeIdentity {
        maintenance: true,
        ..node_1()
    };
    let r = render_for_node(&shared_snapshot(), &maintenance).unwrap();
    assert!(r.is_valid(), "{:?}", r.lint_issues);
    let added = r.content.strip_prefix(usual.content.trim_end()).unwrap();
    assert!(added.contains("kumo.on('smtp_server_mail_from'"), "{added}");
    assert!(added.contains("kumo.reject(421, '4.3.2 "), "{added}");
    assert_eq!(r.init_checksum, usual.init_checksum, "no restart");
}

#[test]
fn same_shared_state_renders_differently_per_node() {
    // iris-2 owns .6 and reaches .5 via iris-1's proxy — the mirror of node_1.
    let mut owner_map = BTreeMap::new();
    owner_map.insert("203.0.113.5".to_string(), "10.70.0.31:5000".to_string());
    let node_2 = NodeIdentity {
        node_id: "iris-2".into(),
        hostname: "mta2.example.com".into(),
        spool_data_path: "/var/spool/kumomta/data".into(),
        spool_meta_path: "/var/spool/kumomta/meta".into(),
        owned_egress_ips: vec!["203.0.113.6".into()],
        egress_owner_map: owner_map,
        maintenance: false,
    };
    let snap = shared_snapshot();
    let c1 = render_for_node(&snap, &node_1()).unwrap().content;
    let c2 = render_for_node(&snap, &node_2).unwrap().content;
    assert_ne!(c1, c2, "same shared state must render per-node differently");
    // Each binds its own IP directly and proxies the other's.
    assert!(c2.contains("source_address = '203.0.113.6'"));
    assert!(c2.contains("socks5_proxy_server = '10.70.0.31:5000'"));
    assert!(c2.contains("listen = '10.70.0.32:2525'"));
}

#[test]
fn own_listener_wins_over_a_colliding_all_nodes_listener() {
    let snap = ConfigSnapshot {
        listeners: vec![
            listener("shared", "0.0.0.0", "shared.example.com", None),
            listener("own", "10.70.0.31", "own.example.com", Some("iris-1")),
        ],
        ..Default::default()
    };
    let c1 = render_for_node(&snap, &node_1()).unwrap().content;
    assert!(c1.contains("listen = '10.70.0.31:2525'"), "{c1}");
    assert!(!c1.contains("listen = '0.0.0.0:2525'"), "{c1}");

    // Another node, without its own listener, still binds the shared one.
    let other = NodeIdentity {
        node_id: "iris-3".into(),
        ..Default::default()
    };
    let c3 = render_for_node(&snap, &other).unwrap().content;
    assert!(c3.contains("listen = '0.0.0.0:2525'"), "{c3}");
    assert!(!c3.contains("10.70.0.31"), "{c3}");
}
