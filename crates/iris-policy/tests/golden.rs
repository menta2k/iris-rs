//! T119 — determinism + stability regression for policy rendering. A large,
//! realistic snapshot must render byte-identically regardless of input ordering
//! (the determinism contract, constitution Principle V), and its checksums must
//! be stable across runs.

use iris_core::entity::{Listener, RoutingRule, Vmta, VmtaGroup, VmtaGroupMember};
use iris_core::snapshot::{DkimSigner, InboundRouteEntry, TlsPolicyEntry};
use iris_core::{ConfigSnapshot, ResolvedGlobalSettings};
use iris_policy::render::render;
use serde_json::json;
use uuid::Uuid;

fn big_snapshot(reversed: bool) -> ConfigSnapshot {
    let mut listeners: Vec<Listener> = (0..8)
        .map(|i| Listener {
            id: Uuid::nil(),
            name: format!("listener-{i:02}"),
            kind: if i % 2 == 0 {
                "submission".into()
            } else {
                "inbound-mx".into()
            },
            bind: "0.0.0.0".into(),
            port: 2500 + i,
            hostname: format!("mx-{i:02}.example.com"),
            relay_allowlist: vec!["10.0.0.0/8".into()],
            tls_enabled: false,
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            require_auth: false,
            max_message_size: 0,
            allowed_from_domains: vec![],
            node_id: None,
            enabled: true,
        })
        .collect();
    let mut vmtas: Vec<Vmta> = (0..8)
        .map(|i| Vmta {
            id: Uuid::nil(),
            name: format!("vmta-{i:02}"),
            ip_address: format!("192.0.2.{i}"),
            ehlo_domain: format!("mta{i}.example.com"),
            tls_mode: "opportunistic".into(),
            egress_identity: None,
            // Exercise the kumo-proxy (cross-node) render branch on some VMTAs.
            proxy_server: if i % 3 == 0 {
                Some(format!("10.0.0.{i}:5000"))
            } else {
                None
            },
            owner_node: None,
            enabled: true,
        })
        .collect();
    let mut dkim: Vec<DkimSigner> = (0..6)
        .map(|i| DkimSigner {
            domain: format!("d{i}.example.com"),
            selector: "default".into(),
            key_path: format!("/etc/iris/dkim/d{i}.pem"),
        })
        .collect();
    let mut tls: Vec<TlsPolicyEntry> = (0..5)
        .map(|i| TlsPolicyEntry {
            domain: format!("t{i}.example.com"),
            mode: "require".into(),
        })
        .collect();
    let mut inbound: Vec<InboundRouteEntry> = (0..4)
        .map(|i| InboundRouteEntry {
            domain: format!("in{i}.example.com"),
            kind: "maildir".into(),
            destination: "/var/mail".into(),
            spam_scan: "tag".into(),
            webhook_sign: false,
            match_kind: "domain".into(),
        })
        .collect();

    if reversed {
        listeners.reverse();
        vmtas.reverse();
        dkim.reverse();
        tls.reverse();
        inbound.reverse();
    }

    ConfigSnapshot {
        global: ResolvedGlobalSettings {
            bounce_domain: "bounce.example.com".into(),
            ..Default::default()
        },
        listeners,
        vmtas,
        vmta_groups: vec![VmtaGroup {
            id: Uuid::nil(),
            name: "pool-a".into(),
            enabled: true,
            members: vec![VmtaGroupMember {
                vmta_id: Uuid::nil(),
                vmta_name: "vmta-00".into(),
                weight: 10,
            }],
        }],
        routing_rules: vec![RoutingRule {
            name: String::new(),
            match_type: "recipient_domain".into(),
            id: Uuid::nil(),
            priority: 100,
            match_header: None,
            match_conditions: json!({}),
            match_recipient: Some("example.com".into()),
            match_sender_ip: None,
            match_sender_domain: None,
            mailclass: "default".into(),
            egress_pool: "pool-a".into(),
            enabled: true,
        }],
        dkim_signers: dkim,
        tls_policies: tls,
        inbound_routes: inbound,
        ..Default::default()
    }
    .sorted()
}

#[test]
fn rendering_is_order_independent_and_stable() {
    let a = render(&big_snapshot(false)).expect("render a");
    let b = render(&big_snapshot(true)).expect("render b");

    assert_eq!(
        a.content, b.content,
        "reordered inputs must render byte-identically"
    );
    assert_eq!(a.checksum, b.checksum, "full checksums must match");
    assert_eq!(
        a.init_checksum, b.init_checksum,
        "init-block checksums must match"
    );
    assert!(
        a.lint_issues.is_empty(),
        "golden snapshot must lint clean: {:?}",
        a.lint_issues
    );

    // Stability: a second render of the same snapshot is identical.
    let c = render(&big_snapshot(false)).expect("render c");
    assert_eq!(a.checksum, c.checksum);
}
