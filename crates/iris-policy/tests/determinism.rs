//! T048 — determinism + dual-checksum behavior (spec SC-003).

use iris_core::entity::{RoutingRule, Vmta, VmtaGroup, VmtaGroupMember};
use iris_core::ConfigSnapshot;
use iris_policy::render;
use uuid::Uuid;

fn vmta(name: &str) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: "10.0.0.1".into(),
        ehlo_domain: "mail.example.com".into(),
        tls_mode: "Opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: None,
        enabled: true,
    }
}

fn rule(priority: i32, mailclass: &str) -> RoutingRule {
    RoutingRule {
        name: String::new(),
        id: Uuid::new_v4(),
        priority,
        match_type: "recipient_domain".into(),
        match_header: None,
        match_conditions: serde_json::json!({}),
        match_recipient: Some("example.com".into()),
        match_sender_ip: None,
        match_sender_domain: None,
        mailclass: mailclass.into(),
        egress_pool: "pool-a".into(),
        enabled: true,
    }
}

#[test]
fn identical_snapshot_renders_identical_bytes() {
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("vmta-b"), vmta("vmta-a")],
        ..Default::default()
    };
    let a = render(&snap).unwrap();
    let b = render(&snap.clone()).unwrap();
    assert_eq!(a.content, b.content, "same snapshot → identical bytes");
    assert_eq!(a.checksum, b.checksum);
}

#[test]
fn input_order_does_not_change_output() {
    // Two snapshots with the same entities in different input order.
    let v1 = vmta("alpha");
    let v2 = vmta("bravo");
    let snap_1 = ConfigSnapshot {
        vmtas: vec![v1.clone(), v2.clone()],
        ..Default::default()
    };
    let snap_2 = ConfigSnapshot {
        vmtas: vec![v2, v1],
        ..Default::default()
    };
    assert_eq!(
        render(&snap_1).unwrap().checksum,
        render(&snap_2).unwrap().checksum,
        "reordered equal input → identical checksum",
    );
}

#[test]
fn equal_priority_rules_render_stably() {
    let r1 = rule(100, "classA");
    let r2 = rule(100, "classB");
    let snap_1 = ConfigSnapshot {
        routing_rules: vec![r1.clone(), r2.clone()],
        ..Default::default()
    };
    let snap_2 = ConfigSnapshot {
        routing_rules: vec![r2, r1],
        ..Default::default()
    };
    assert_eq!(
        render(&snap_1).unwrap().checksum,
        render(&snap_2).unwrap().checksum,
        "equal-priority rules sort by stable id → identical output",
    );
}

#[test]
fn init_checksum_isolates_listener_changes() {
    use iris_core::entity::Listener;
    let base = ConfigSnapshot::default();
    let with_vmta = ConfigSnapshot {
        vmtas: vec![vmta("x")],
        ..Default::default()
    };
    let with_listener = ConfigSnapshot {
        listeners: vec![Listener {
            id: Uuid::new_v4(),
            name: "mx".into(),
            kind: "inbound-mx".into(),
            bind: "0.0.0.0".into(),
            port: 25,
            hostname: "mx.example.com".into(),
            relay_allowlist: vec![],
            tls_enabled: false,
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            require_auth: false,
            max_message_size: 0,
            allowed_from_domains: vec![],
            node_id: None,
            enabled: true,
        }],
        ..Default::default()
    };

    let base_r = render(&base).unwrap();
    let vmta_r = render(&with_vmta).unwrap();
    let listener_r = render(&with_listener).unwrap();

    // A VMTA-only change alters the full checksum but NOT the init block.
    assert_ne!(base_r.checksum, vmta_r.checksum);
    assert_eq!(
        base_r.init_checksum, vmta_r.init_checksum,
        "vmta change → reload, not restart"
    );

    // A listener change alters the init block (→ restart).
    assert_ne!(
        base_r.init_checksum, listener_r.init_checksum,
        "listener change → restart"
    );
}

#[test]
fn group_member_order_is_stable() {
    let vid1 = Uuid::new_v4();
    let vid2 = Uuid::new_v4();
    let mk = |members: Vec<VmtaGroupMember>| ConfigSnapshot {
        vmta_groups: vec![VmtaGroup {
            id: Uuid::new_v4(),
            name: "pool-a".into(),
            enabled: true,
            members,
        }],
        ..Default::default()
    };
    let m1 = VmtaGroupMember {
        vmta_id: vid1,
        vmta_name: "a".into(),
        weight: 1,
    };
    let m2 = VmtaGroupMember {
        vmta_id: vid2,
        vmta_name: "b".into(),
        weight: 2,
    };
    assert_eq!(
        render(&mk(vec![m1.clone(), m2.clone()])).unwrap().checksum,
        render(&mk(vec![m2, m1])).unwrap().checksum,
    );
}
