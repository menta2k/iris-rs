//! A small configuration and shortcuts.

use iris_core::entity::{Listener, RoutingRule, Vmta, VmtaGroup, VmtaGroupMember};
use iris_core::simulation::{Header, SimulatedMessage};
use iris_core::snapshot::InboundRouteEntry;
use iris_core::ConfigSnapshot;
use iris_simulator::{simulate, Facts, Simulation};
use uuid::Uuid;

fn vmta(name: &str, ip: &str) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.example.com"),
        tls_mode: "opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: None,
        enabled: true,
    }
}

/// Mail of the class `bulk` goes to a group of two addresses.
pub fn snapshot() -> ConfigSnapshot {
    let vmtas = vec![vmta("a", "192.0.2.1"), vmta("b", "192.0.2.2")];
    let members = vmtas.iter().zip([1, 3]).map(|(v, weight)| VmtaGroupMember {
        vmta_id: v.id,
        vmta_name: v.name.clone(),
        weight,
    });
    ConfigSnapshot {
        listeners: vec![Listener {
            id: Uuid::new_v4(),
            name: "in".into(),
            kind: "submission".into(),
            bind: "0.0.0.0".into(),
            port: 25,
            hostname: "mx.example.com".into(),
            relay_allowlist: vec!["10.0.0.0/8".into()],
            tls_enabled: false,
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            require_auth: false,
            max_message_size: 0,
            allowed_from_domains: vec![],
            node_id: None,
            enabled: true,
        }],
        vmta_groups: vec![VmtaGroup {
            id: Uuid::new_v4(),
            name: "bulk".into(),
            enabled: true,
            members: members.collect(),
        }],
        routing_rules: vec![RoutingRule {
            name: String::new(),
            id: Uuid::new_v4(),
            priority: 1,
            match_type: "mailclass".into(),
            match_header: Some("X-Mail-Class".into()),
            match_conditions: serde_json::json!({ "equals": "bulk" }),
            match_recipient: None,
            match_sender_ip: None,
            match_sender_domain: None,
            mailclass: "bulk".into(),
            egress_pool: "bulk".into(),
            enabled: true,
        }],
        vmtas,
        ..Default::default()
    }
}

pub fn with_redis() -> ConfigSnapshot {
    let mut s = snapshot();
    s.global.suppression_redis_url = "redis://127.0.0.1:6379/0".into();
    s
}

pub fn route(domain: &str, by: &str, kind: &str, destination: &str) -> InboundRouteEntry {
    InboundRouteEntry {
        domain: domain.into(),
        kind: kind.into(),
        destination: destination.into(),
        spam_scan: "off".into(),
        webhook_sign: false,
        match_kind: by.into(),
    }
}

pub fn message() -> SimulatedMessage {
    SimulatedMessage {
        sender: "news@example.com".into(),
        recipient: "joe@example.org".into(),
        ..Default::default()
    }
}

pub fn with_header(name: &str, value: &str) -> SimulatedMessage {
    SimulatedMessage {
        headers: vec![Header {
            name: name.into(),
            value: value.into(),
        }],
        ..message()
    }
}

pub fn simulated(s: &ConfigSnapshot, m: &SimulatedMessage, facts: &Facts) -> Simulation {
    let policy = iris_policy::render(s).unwrap();
    assert!(policy.is_valid(), "{:?}", policy.lint_issues);
    simulate(&policy.content, m, facts).unwrap()
}

pub fn run(s: &ConfigSnapshot, m: &SimulatedMessage) -> Simulation {
    simulated(s, m, &Facts::default())
}

pub fn told(s: &Simulation, text: &str) -> bool {
    s.steps.iter().any(|step| step.text.contains(text))
}
