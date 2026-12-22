//! Routing-rule rendering: a `match_sender_ip` rule must render a source-IP
//! test in `smtp_server_message_received` that sets the tenant (egress pool),
//! and the policy must still lint clean.

use iris_core::entity::{RoutingRule, Vmta};
use iris_core::ConfigSnapshot;
use iris_policy::render;
use serde_json::json;
use uuid::Uuid;

fn vmta(name: &str, ip: &str) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.egress.test"),
        tls_mode: "opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        enabled: true,
    }
}

fn sender_ip_rule(ip: &str, pool: &str) -> RoutingRule {
    RoutingRule {
        id: Uuid::new_v4(),
        priority: 5,
        match_header: None,
        match_conditions: json!({}),
        match_recipient: None,
        match_sender_ip: Some(ip.into()),
        mailclass: String::new(),
        egress_pool: pool.into(),
        enabled: true,
    }
}

#[test]
fn sender_ip_rule_renders_source_ip_tenant_selection() {
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("v-transactional", "10.70.0.31")],
        routing_rules: vec![sender_ip_rule("10.70.0.60", "transactional")],
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(
        rendered.is_valid(),
        "rendered policy must lint clean; issues: {:?}",
        rendered.lint_issues
    );
    let c = rendered.content;
    // The source IP is derived from kumod's received_from meta (ip:port) and
    // compared to the rule's IP; on a match the tenant (pool) is set.
    assert!(
        c.contains("received_from") && c.contains("'10.70.0.60'"),
        "expected a received_from source-IP test for the rule IP:\n{c}"
    );
    assert!(
        c.contains("msg:set_meta('tenant', 'transactional')"),
        "expected the matched rule to set the tenant to its pool:\n{c}"
    );
}

#[test]
fn disabled_sender_ip_rule_is_not_rendered() {
    let mut rule = sender_ip_rule("10.70.0.60", "transactional");
    rule.enabled = false;
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("v-transactional", "10.70.0.31")],
        routing_rules: vec![rule],
        ..Default::default()
    };
    let c = render(&snap).unwrap().content;
    assert!(
        !c.contains("'10.70.0.60'"),
        "a disabled rule must not render:\n{c}"
    );
}
