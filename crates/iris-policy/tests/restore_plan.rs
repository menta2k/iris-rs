//! Spec 011 US3: what is in the way of a restore, and what it changes.

mod support;

use iris_core::snapshot::InboundRouteEntry;
use iris_core::{
    stored_snapshot, CatalogCredential, CatalogDkim, CatalogInbound, ConfigCatalog, RestoreChange,
    Revision, TlsPolicyEntry,
};
use iris_policy::{assemble, plan_restore, touched, Entity, RestorePlan};
use serde_json::Value;
use support::{group, listener, rule, version, vmta};

fn catalog() -> ConfigCatalog {
    let a = vmta("a", "10.0.0.1");
    let mut submission = listener("submission", Some("n1"));
    submission.require_auth = true;
    ConfigCatalog {
        record_message_events: false,
        add_message_id: false,
        record_message_facts: false,
        causes: Default::default(),
        max_retry_secs: None,
        onboarding_tests: vec![],
        warmups: vec![],
        listeners: vec![submission],
        vmta_groups: vec![group("pool", &[&a])],
        vmtas: vec![a],
        routing_rules: vec![rule(10, "pool")],
        dkim: vec![CatalogDkim {
            domain: "example.com".into(),
            selector: "s1".into(),
            enabled: true,
        }],
        tls_policies: vec![TlsPolicyEntry {
            domain: "example.com".into(),
            mode: "require".into(),
        }],
        inbound_routes: vec![CatalogInbound {
            route: InboundRouteEntry {
                domain: "example.com".into(),
                kind: "webhook".into(),
                destination: "https://hook.example/x".into(),
                spam_scan: "off".into(),
                webhook_sign: true,
                match_kind: "domain".into(),
            },
            enabled: true,
            has_secret: true,
        }],
        credentials: vec![CatalogCredential {
            username: "user".into(),
            enabled: true,
        }],
        bounce_domain: String::new(),
        signed_return_addresses: false,
        cluster_throttles: false,
        default_route: String::new(),
        nodes: vec!["n1".into(), "n2".into()],
    }
}

fn stored(catalog: &ConfigCatalog) -> Value {
    stored_snapshot(&assemble(catalog, Default::default())).unwrap()
}

fn plan_for(snapshot: Value, format: i32, now: &ConfigCatalog) -> (RestorePlan, RestoreChange) {
    let mut v = version(7, snapshot, "r");
    v.policy_format = format;
    let current = assemble(now, Default::default());
    plan_restore(&v, now, (&current, &stored(now)), Revision("base".into())).unwrap()
}

fn plan(then: &ConfigCatalog, now: &ConfigCatalog) -> (RestorePlan, RestoreChange) {
    plan_for(stored(then), 1, now)
}

#[test]
fn nothing_changes_if_nothing_changed() {
    let (plan, change) = plan(&catalog(), &catalog());
    // Ids are random, so this compares two different catalogs with the same names.
    assert_eq!(
        plan.obstacles
            .iter()
            .filter(|o| o.code != "NAME_TAKEN")
            .count(),
        0
    );
    let same = catalog();
    let (p, c) = plan_for(stored(&same), 1, &same);
    assert!(p.changes.is_empty() && p.disabled.is_empty() && p.removed.is_empty());
    assert!(p.obstacles.is_empty() && p.not_restorable.is_empty());
    assert!(touched(&c).is_empty());
    assert!(!touched(&change).is_empty());
}

#[test]
fn every_obstacle_is_found() {
    type Edit = fn(&mut ConfigCatalog);
    let then = catalog();
    let edits: [(&str, Edit); 6] = [
        ("DKIM_KEY_MISSING", |c| c.dkim.clear()),
        ("NODE_MISSING", |c| c.nodes = vec!["n2".into()]),
        ("WEBHOOK_SECRET_MISSING", |c| c.inbound_routes.clear()),
        ("WEBHOOK_SECRET_MISSING", |c| {
            c.inbound_routes[0].has_secret = false;
        }),
        ("SMTP_USER_MISSING", |c| c.credentials.clear()),
        ("NAME_TAKEN", |c| c.vmtas[0].id = uuid::Uuid::new_v4()),
    ];
    for (code, edit) in edits {
        let mut now = then.clone();
        edit(&mut now);
        let (plan, _) = plan(&then, &now);
        let codes: Vec<_> = plan.obstacles.iter().map(|o| o.code).collect();
        assert_eq!(codes, [code]);
    }
}

/// Spec 018: a version from before a key was replaced can be restored, with the new key.
#[test]
fn a_replaced_signing_key_stays() {
    let then = catalog();
    let mut now = then.clone();
    now.dkim[0].selector = "s2".into();
    let (plan, change) = plan(&then, &now);
    assert!(plan.obstacles.is_empty() && plan.changes.is_empty());
    assert!(change.dkim.is_empty());
    assert_eq!(plan.not_restorable.len(), 1);
}

#[test]
fn other_formats_are_refused_without_a_guess() {
    let now = catalog();
    let mut old = stored(&now);
    old.as_object_mut().unwrap().remove("node_scoped");
    old["listeners"][0]
        .as_object_mut()
        .unwrap()
        .remove("node_id");
    old["vmtas"][0]
        .as_object_mut()
        .unwrap()
        .remove("owner_node");
    for (snapshot, format, code) in [
        (stored(&now), 8, "FORMAT_NOT_SUPPORTED"),
        (
            serde_json::json!({ "listeners": 1 }),
            1,
            "FORMAT_NOT_SUPPORTED",
        ),
        (old, 1, "NO_NODE_ASSIGNMENT"),
    ] {
        let (plan, change) = plan_for(snapshot, format, &now);
        assert_eq!(plan.obstacles[0].code, code);
        assert!(plan.disabled.is_empty() && touched(&change).is_empty());
    }
}

/// Without a cluster there are no registered nodes to check.
#[test]
fn nodes_are_only_checked_in_a_cluster() {
    let mut now = catalog();
    now.nodes.clear();
    let (plan, _) = plan_for(stored(&now), 1, &now);
    assert!(plan.obstacles.is_empty());
}

#[test]
fn newer_entries_are_disabled_or_removed() {
    let then = catalog();
    let mut now = then.clone();
    now.vmtas.push(vmta("new", "10.0.0.9"));
    let mut off = vmta("off", "10.0.0.8");
    off.enabled = false;
    now.vmtas.push(off);
    now.routing_rules.push(rule(20, "new"));
    now.dkim.push(CatalogDkim {
        domain: "new.example".into(),
        selector: "s".into(),
        enabled: true,
    });
    now.tls_policies.push(TlsPolicyEntry {
        domain: "new.example".into(),
        mode: "relax".into(),
    });
    let (plan, change) = plan(&then, &now);
    let disabled: Vec<_> = plan
        .disabled
        .iter()
        .map(|e| (e.entity, e.name.as_str()))
        .collect();
    assert_eq!(
        disabled,
        [
            (Entity::Vmta, "new"),
            (Entity::RoutingRule, "priority 20 to new"),
            (Entity::Dkim, "new.example")
        ]
    );
    assert_eq!(plan.removed[0].name, "new.example");
    assert!(plan.changes.is_empty(), "listed once: {:?}", plan.changes);
    assert_eq!(change.vmtas.len(), 1);
    assert!(!change.vmtas[0].enabled && change.vmtas[0].ip_address == "10.0.0.9");
    assert_eq!(change.dkim, [("new.example".to_string(), false)]);
    assert_eq!(change.removed_tls_policies, ["new.example"]);
}

#[test]
fn changed_entries_go_back() {
    let then = catalog();
    let mut now = then.clone();
    now.vmtas[0].ip_address = "10.9.9.9".into();
    now.dkim[0].enabled = false;
    now.inbound_routes[0].enabled = false;
    now.routing_rules.clear();
    let (plan, change) = plan(&then, &now);
    assert!(plan.obstacles.is_empty(), "{:?}", plan.obstacles);
    assert_eq!(plan.changes.len(), 4);
    assert_eq!(change.vmtas, then.vmtas);
    assert_eq!(change.routing_rules, then.routing_rules);
    assert_eq!(change.dkim, [("example.com".to_string(), true)]);
    assert!(change.inbound_routes[0].1);
    assert_eq!(touched(&change).len(), 4);
}

/// Versions from before rules had names do not remove them.
#[test]
fn names_of_routing_rules_stay() {
    let then = catalog();
    let mut now = then.clone();
    now.routing_rules[0].name = "News".into();
    let (same, change) = plan(&then, &now);
    assert!(same.changes.is_empty(), "{:?}", same.changes);
    assert!(change.routing_rules.is_empty());
    now.routing_rules[0].priority = 99;
    let (back, change) = plan(&then, &now);
    assert_eq!(back.changes[0].name, "News");
    let rule = &change.routing_rules[0];
    assert_eq!((rule.name.as_str(), rule.priority), ("News", 10));
}

/// Passwords in addresses are not kept, so the current one stays. If there is none, the
/// restore is refused instead of saving a masked address.
#[test]
fn webhook_addresses_with_passwords() {
    let mut then = catalog();
    then.inbound_routes[0].route.destination = "https://u:old@hook.example/x?k=old".into();
    let mut now = then.clone();
    let current = "https://u:new@hook.example/x?k=new";
    now.inbound_routes[0].route.destination = current.into();
    now.inbound_routes[0].route.spam_scan = "tag".into();
    let (p, change) = plan(&then, &now);
    assert!(p.obstacles.is_empty(), "{:?}", p.obstacles);
    assert_eq!(change.inbound_routes[0].0.destination, current);
    assert_eq!(change.inbound_routes[0].0.spam_scan, "off");

    now.inbound_routes[0].route.destination = "https://other.example/".into();
    let (p, _) = plan(&then, &now);
    assert_eq!(p.obstacles[0].code, "WEBHOOK_ADDRESS_INCOMPLETE");
}

/// A login that was switched off is not switched on again by a restore.
#[test]
fn users_and_file_settings_are_listed_as_not_restorable() {
    let then = catalog();
    let mut now = then.clone();
    now.credentials[0].enabled = false;
    let mut snapshot = stored(&then);
    snapshot["global"]["rspamd_url"] = "http://old".into();
    let (plan, change) = plan_for(snapshot, 1, &now);
    assert!(plan.obstacles.is_empty() && touched(&change).is_empty());
    let not: Vec<_> = plan.not_restorable.iter().map(|d| d.entity).collect();
    assert_eq!(not, [Entity::SmtpAuthUser, Entity::Global]);
}
