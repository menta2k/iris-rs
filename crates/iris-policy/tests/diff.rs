//! Spec 011 US2: what differs between two configurations.

mod support;

use iris_core::snapshot::{DkimSigner, InboundRouteEntry, TlsPolicyEntry};
use iris_core::{stored_snapshot, ConfigSnapshot};
use iris_policy::{diff, policy_diff, summary, Change, Entity};
use serde_json::{json, Value};
use support::{group, listener, rule, vmta};

fn full() -> ConfigSnapshot {
    let a = vmta("a", "10.0.0.1");
    ConfigSnapshot {
        listeners: vec![listener("submission", None)],
        vmta_groups: vec![group("pool", &[&a])],
        vmtas: vec![a],
        routing_rules: vec![rule(10, "pool")],
        dkim_signers: vec![DkimSigner {
            domain: "example.com".into(),
            selector: "s1".into(),
            key_path: "/keys/s1".into(),
        }],
        tls_policies: vec![TlsPolicyEntry {
            domain: "example.com".into(),
            mode: "require".into(),
        }],
        inbound_routes: vec![InboundRouteEntry {
            domain: "example.com".into(),
            kind: "webhook".into(),
            destination: "https://u:LEAK@hook.example/x?key=LEAK".into(),
            ..Default::default()
        }],
        smtp_auth_users: vec!["user".into()],
        node_scoped: true,
        ..Default::default()
    }
}

fn json(s: &ConfigSnapshot) -> Value {
    serde_json::to_value(s).unwrap()
}

#[test]
fn every_entity_is_added_removed_and_changed() {
    let (empty, a) = (json(&ConfigSnapshot::default()), full());
    let added = diff(&empty, &json(&a));
    let entities: Vec<_> = added.iter().map(|d| d.entity).collect();
    assert_eq!(
        entities,
        [
            Entity::Listener,
            Entity::Vmta,
            Entity::VmtaGroup,
            Entity::RoutingRule,
            Entity::Dkim,
            Entity::TlsPolicy,
            Entity::InboundRoute,
            Entity::SmtpAuthUser
        ]
    );
    assert!(added.iter().all(|d| d.change == Change::Added));
    let removed = diff(&json(&a), &empty);
    assert_eq!(removed.len(), 8);
    assert!(removed.iter().all(|d| d.change == Change::Removed));

    let mut b = a.clone();
    b.listeners[0].port = 25;
    b.vmtas[0].ip_address = "10.0.0.2".into();
    b.vmta_groups[0].members[0].weight = 20;
    b.routing_rules[0].mailclass = "news".into();
    b.dkim_signers[0].selector = "s2".into();
    b.tls_policies[0].mode = "relax".into();
    b.inbound_routes[0].spam_scan = "tag".into();
    b.global.cluster_throttles = true;
    let changed: Vec<_> = diff(&json(&a), &json(&b))
        .into_iter()
        .map(|d| {
            (
                d.entity,
                d.change,
                d.fields[0].field.clone(),
                d.fields.len(),
            )
        })
        .collect();
    let field = |e, f: &str| (e, Change::Changed, f.to_string(), 1);
    assert_eq!(
        changed,
        [
            field(Entity::Listener, "port"),
            field(Entity::Vmta, "ip_address"),
            field(Entity::VmtaGroup, "members"),
            field(Entity::RoutingRule, "mailclass"),
            field(Entity::Dkim, "selector"),
            field(Entity::TlsPolicy, "mode"),
            field(Entity::InboundRoute, "spam_scan"),
            field(Entity::Global, "cluster_throttles"),
        ]
    );
}

#[test]
fn a_rename_is_one_change_and_a_recreated_entry_is_matched_by_name() {
    let a = full();
    let mut renamed = a.clone();
    renamed.vmtas[0].name = "z".into();
    let d = diff(&json(&a), &json(&renamed));
    assert_eq!(
        (d.len(), d[0].change, d[0].name.as_str()),
        (1, Change::Changed, "z")
    );

    let mut recreated = a.clone();
    recreated.vmtas[0].id = uuid::Uuid::new_v4();
    recreated.vmtas[0].ip_address = "10.0.0.9".into();
    let d = diff(&json(&a), &json(&recreated));
    assert_eq!((d.len(), d[0].change), (1, Change::Changed));
}

/// Two entries that swapped names must not be matched by name.
#[test]
fn ids_go_before_names() {
    let mut a = full();
    a.vmtas.push(vmta("b", "10.0.0.2"));
    let mut b = a.clone();
    b.vmtas[0].name = "b".into();
    b.vmtas[1].name = "a".into();
    let d = diff(&json(&a), &json(&b));
    assert_eq!(d.len(), 2);
    assert!(d
        .iter()
        .all(|d| d.fields.len() == 1 && d.fields[0].field == "name"));
}

#[test]
fn credentials_in_urls_are_masked() {
    let mut a = full();
    a.global.suppression_redis_url = "redis://:LEAK@h".into();
    let mut b = a.clone();
    b.inbound_routes[0].destination = "https://u:LEAK2@other.example/x?key=LEAK2".into();
    let d = diff(&json(&a), &json(&b));
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].fields[0].old, "https://***@hook.example/x?***");
    assert_eq!(d[0].fields[0].new, "https://***@other.example/x?***");
    let all = diff(&json(&ConfigSnapshot::default()), &json(&a));
    assert!(!serde_json::to_string(&all).unwrap().contains("LEAK"));
}

#[test]
fn file_settings_and_users_cannot_be_restored() {
    let a = full();
    let mut b = a.clone();
    b.global.rspamd_url = "http://rspamd".into();
    b.smtp_auth_users.push("other".into());
    b.dkim_signers[0].key_path = "/other/s1".into();
    b.vmtas[0].enabled = false;
    let restorable: Vec<_> = diff(&json(&a), &json(&b))
        .into_iter()
        .map(|d| (d.entity, d.restorable))
        .collect();
    assert_eq!(
        restorable,
        [
            (Entity::Vmta, true),
            (Entity::Dkim, false),
            (Entity::SmtpAuthUser, false),
            (Entity::Global, false)
        ]
    );
}

/// Fields that an old release did not write are not reported as changes.
#[test]
fn snapshots_of_old_releases_can_be_compared() {
    let new = json(&full());
    let mut old = new.clone();
    old.as_object_mut().unwrap().remove("node_scoped");
    let listener = old["listeners"][0].as_object_mut().unwrap();
    listener.remove("node_id");
    listener.remove("allowed_from_domains");
    old["global"].as_object_mut().unwrap().remove("shaping");
    assert_eq!(diff(&old, &new), []);
    assert_eq!(diff(&json!({}), &json!({ "future": 1 })), []);
}

#[test]
fn summary_and_policy_text() {
    let (a, mut b) = (full(), full());
    b.vmtas.push(vmta("b", "10.0.0.2"));
    let s = summary(&diff(&json(&a), &json(&b)));
    assert_eq!(s["vmta"]["added"], 1);
    assert_eq!(policy_diff(("v1", "a\n"), ("v2", "a\n")), "");
    let text = policy_diff(("v1", "a\nb\n"), ("v2", "a\nc\n"));
    assert!(
        text.starts_with("--- v1\n+++ v2\n") && text.contains("-b\n+c\n"),
        "{text}"
    );
}

/// A small generator, so that no dependency is needed for this.
fn generated(seed: u64) -> ConfigSnapshot {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = |max: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % max
    };
    let vmtas: Vec<_> = (0..next(6))
        .map(|i| {
            let mut v = vmta(&format!("v{i}"), &format!("10.0.{}.{i}", next(250)));
            v.enabled = next(3) > 0;
            v
        })
        .collect();
    let members: Vec<_> = vmtas.iter().filter(|_| next(2) == 0).collect();
    ConfigSnapshot {
        listeners: (0..next(5))
            .map(|i| listener(&format!("l{i}"), (next(2) == 0).then_some("n1")))
            .collect(),
        vmta_groups: vec![group("pool", &members)],
        routing_rules: (0..next(5)).map(|i| rule(i as i32 % 2, "pool")).collect(),
        vmtas,
        ..full()
    }
}

#[test]
fn properties_hold_for_generated_configurations() {
    for seed in 1..200 {
        let (a, b) = (generated(seed), generated(seed + 1000));
        let (ja, jb) = (stored_snapshot(&a).unwrap(), stored_snapshot(&b).unwrap());
        assert_eq!(diff(&ja, &ja), [], "seed {seed}");
        let there = diff(&ja, &jb);
        assert_eq!(there, diff(&ja, &jb), "the order is stable");
        let back = diff(&jb, &ja);
        assert_eq!(there.len(), back.len(), "seed {seed}");
        let count = |d: &[iris_policy::Difference], c| d.iter().filter(|x| x.change == c).count();
        assert_eq!(count(&there, Change::Added), count(&back, Change::Removed));
        // Input order does not matter.
        let mut shuffled = a.clone();
        shuffled.vmtas.reverse();
        shuffled.listeners.reverse();
        assert_eq!(diff(&ja, &stored_snapshot(&shuffled).unwrap()), []);
    }
}
