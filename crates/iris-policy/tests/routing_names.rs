//! Spec 029: the policy notes which routing rule a message matched.

mod support;

use iris_core::entity::RoutingRule;
use iris_core::ConfigSnapshot;
use iris_policy::render;
use serde_json::json;
use support::rule;

fn policy(rules: Vec<RoutingRule>) -> String {
    rendered(rules).content
}

fn rendered(rules: Vec<RoutingRule>) -> iris_core::RenderedPolicy {
    let snapshot = ConfigSnapshot {
        routing_rules: rules,
        global: iris_core::ResolvedGlobalSettings {
            log_hook_url: "http://127.0.0.1:1/log".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let policy = render(&snapshot).unwrap();
    assert!(policy.is_valid(), "{:?}", policy.lint_issues);
    policy
}

#[test]
fn the_name_is_noted_and_logged() {
    let named = RoutingRule {
        name: "It's news".into(),
        match_type: "recipient_domain".into(),
        match_recipient: Some("a.test".into()),
        ..rule(1, "pool")
    };
    let text = policy(vec![named]);
    let set = r"msg:set_meta('iris_rule', 'It\'s news'); msg:set_meta('tenant', 'pool')";
    assert!(text.contains(set), "{text}");
    assert!(text.contains("log_parameters = { meta = { 'iris_rule' } },"));
    assert!(
        text.contains("msg:set_meta('iris_rule', '')"),
        "none matched"
    );
}

/// KumoMTA reads the fields of its log records only when it starts.
#[test]
fn kumomta_restarts_for_the_first_rule_but_not_for_others() {
    let named = |name: &str| RoutingRule {
        name: name.into(),
        ..rule(1, "pool")
    };
    let none = rendered(vec![]).init_checksum;
    let one = rendered(vec![named("a")]).init_checksum;
    assert_ne!(none, one);
    assert_eq!(one, rendered(vec![named("b"), named("c")]).init_checksum);
}

#[test]
fn nothing_is_noted_without_a_rule_in_use() {
    let off = RoutingRule {
        enabled: false,
        ..rule(1, "pool")
    };
    assert!(!policy(vec![off]).contains("iris_rule"));
    assert_eq!(policy(vec![]).matches("log_parameters").count(), 0);
}

#[test]
fn a_rule_without_a_name_says_what_it_matches() {
    let of = |kind: &str| RoutingRule {
        name: String::new(),
        match_type: kind.into(),
        match_header: None,
        match_conditions: json!({}),
        match_recipient: Some("a.test".into()),
        match_sender_ip: Some("10.0.0.1".into()),
        match_sender_domain: None,
        ..rule(7, "pool")
    };
    assert_eq!(of("recipient_domain").label(), "a.test to pool");
    assert_eq!(of("sender_ip").label(), "10.0.0.1 to pool");
    let header = RoutingRule {
        match_header: Some("X-Class".into()),
        match_conditions: json!({ "equals": "news" }),
        ..of("mailclass")
    };
    assert_eq!(header.label(), "X-Class: news to pool");
    let any = RoutingRule {
        match_conditions: json!({ "any": [{ "header": "X-A", "value": "b" }] }),
        ..header
    };
    assert_eq!(any.label(), "X-A: b to pool");
    assert_eq!(of("mailclass").label(), "priority 7 to pool");
    let long = RoutingRule {
        egress_pool: "п".repeat(300),
        ..of("sender_ip")
    };
    assert_eq!(long.label().chars().count(), 100);
}
