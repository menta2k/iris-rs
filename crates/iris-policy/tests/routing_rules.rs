//! Routing-rule rendering: a `match_sender_ip` rule must render a source-IP
//! test in `smtp_server_message_received` that sets the tenant (egress pool),
//! and the policy must still lint clean.

use iris_core::entity::{RoutingRule, Vmta, VmtaGroup};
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
        owner_node: None,
        enabled: true,
    }
}

fn sender_ip_rule(ip: &str, pool: &str) -> RoutingRule {
    RoutingRule {
        name: String::new(),
        id: Uuid::new_v4(),
        priority: 5,
        match_type: "sender_ip".into(),
        match_header: None,
        match_conditions: json!({}),
        match_recipient: None,
        match_sender_ip: Some(ip.into()),
        match_sender_domain: None,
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

fn recipient_rule(match_type: &str, value: &str, pool: &str) -> RoutingRule {
    RoutingRule {
        name: String::new(),
        id: Uuid::new_v4(),
        priority: 10,
        match_type: match_type.into(),
        match_header: None,
        match_conditions: json!({}),
        match_recipient: Some(value.into()),
        match_sender_ip: None,
        match_sender_domain: None,
        mailclass: String::new(),
        egress_pool: pool.into(),
        enabled: true,
    }
}

#[test]
fn recipient_email_rule_matches_full_address() {
    // A recipient_email rule compares the WHOLE address (user@domain), not just
    // the domain — this is the capability a domain-only match cannot express.
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("v-x", "10.70.0.31")],
        routing_rules: vec![recipient_rule("recipient_email", "vip@example.com", "vip")],
        ..Default::default()
    };
    let c = render(&snap).unwrap().content;
    assert!(
        c.contains("msg:recipient().user")
            && c.contains("msg:recipient().domain")
            && c.contains("'vip@example.com'"),
        "expected a full-address comparison for a recipient_email rule:\n{c}"
    );
    assert!(c.contains("msg:set_meta('tenant', 'vip')"), "{c}");
}

#[test]
fn recipient_domain_rule_matches_domain_only() {
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("v-x", "10.70.0.31")],
        routing_rules: vec![recipient_rule("recipient_domain", "example.com", "bulk")],
        ..Default::default()
    };
    let c = render(&snap).unwrap().content;
    assert!(
        c.contains("msg:recipient().domain == 'example.com'")
            && !c.contains("msg:recipient().user"),
        "a recipient_domain rule compares the domain only:\n{c}"
    );
}

#[test]
fn legacy_empty_match_type_still_renders_domain() {
    // Rows created before match types existed carry an empty match_type and must
    // keep their original domain-match behaviour.
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("v-x", "10.70.0.31")],
        routing_rules: vec![recipient_rule("", "legacy.example", "legacy")],
        ..Default::default()
    };
    let c = render(&snap).unwrap().content;
    assert!(
        c.contains("msg:recipient().domain == 'legacy.example'"),
        "empty match_type must fall back to a domain match:\n{c}"
    );
}

#[test]
fn mailclass_rule_chains_conditions_as_or() {
    // A mailclass rule may carry an OR-list of {header, value} conditions; each
    // renders its own tenant test, all pinning the same egress pool — so any one
    // matching routes the message (parity with the original iris).
    let snap = ConfigSnapshot {
        vmtas: vec![vmta("v-x", "10.70.0.31")],
        routing_rules: vec![RoutingRule {
            name: String::new(),
            id: Uuid::new_v4(),
            priority: 1,
            match_type: "mailclass".into(),
            match_header: None,
            match_conditions: json!({
                "any": [
                    {"header": "X-Mail-Class", "value": "bulk"},
                    {"header": "X-Campaign", "value": "newsletter"}
                ]
            }),
            match_recipient: None,
            match_sender_ip: None,
            match_sender_domain: None,
            mailclass: "bulk".into(),
            egress_pool: "promo".into(),
            enabled: true,
        }],
        ..Default::default()
    };
    let c = render(&snap).unwrap().content;
    assert!(
        c.contains("get_first_named_header_value('X-Mail-Class') == 'bulk'"),
        "first condition must render:\n{c}"
    );
    assert!(
        c.contains("get_first_named_header_value('X-Campaign') == 'newsletter'"),
        "second (chained) condition must render:\n{c}"
    );
    // Both conditions route to the same pool.
    assert_eq!(
        c.matches("msg:set_meta('tenant', 'promo')").count(),
        2,
        "both conditions pin the same egress pool:\n{c}"
    );
}

#[test]
fn a_rule_can_name_a_single_vmta() {
    let single = "return kumo.make_egress_pool { name = pool_name, entries = { { name = pool_name";
    let mut snap = ConfigSnapshot {
        vmtas: vec![vmta("v1", "10.70.0.31"), vmta("v2", "10.70.0.32")],
        routing_rules: vec![sender_ip_rule("10.70.0.60", "v1")],
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(rendered.is_valid(), "{:?}", rendered.lint_issues);
    assert_eq!(rendered.content.matches(single).count(), 1, "only v1");
    assert!(rendered.content.contains("if pool_name == 'v1' then"));

    // A group of the same name keeps its meaning.
    snap.vmta_groups = vec![VmtaGroup {
        id: Uuid::new_v4(),
        name: "v1".into(),
        enabled: true,
        members: vec![],
    }];
    assert!(!render(&snap).unwrap().content.contains(single));

    snap.vmta_groups.clear();
    snap.vmtas[0].enabled = false;
    assert!(!render(&snap).unwrap().content.contains(single));
    snap.vmtas[0].enabled = true;
    snap.routing_rules[0].enabled = false;
    assert!(!render(&snap).unwrap().content.contains(single));
}
