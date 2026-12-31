//! Spec 041: with the switch on, every log record says how its message was submitted,
//! routed and signed. With it off the policy is what it was.

use iris_core::snapshot::{DkimSigner, ResolvedGlobalSettings, CURRENT_POLICY_FORMAT};
use iris_core::ConfigSnapshot;
use iris_policy::render;

fn snapshot(facts: bool) -> ConfigSnapshot {
    ConfigSnapshot {
        global: ResolvedGlobalSettings {
            log_hook_url: "http://iris:8080/log".into(),
            record_message_facts: facts,
            ..Default::default()
        },
        dkim_signers: vec![DkimSigner {
            domain: "Example.com".into(),
            selector: "s1".into(),
            key_path: "/etc/iris/dkim/example.com.pem".into(),
        }],
        ..Default::default()
    }
}

const FACTS: &str =
    "'received_via', 'received_from', 'authn_id', 'authz_id', 'iris_group', 'iris_dkim'";

#[test]
fn the_log_records_carry_the_facts() {
    let r = render(&snapshot(true)).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    let line = format!("log_parameters = {{ meta = {{ {FACTS} }} }},");
    assert!(r.content.contains(&line), "{}", r.content);
    assert!(
        r.content
            .contains("msg:set_meta('iris_dkim', 'Example.com/s1')"),
        "{}",
        r.content
    );
}

#[test]
fn none_is_noted_before_anything_is_chosen_or_signed() {
    let r = render(&snapshot(true)).unwrap();
    let c = &r.content;
    assert!(
        c.contains("if _g == nil or _g == '' then _g = '-' end"),
        "{c}"
    );
    let none = c
        .find("msg:set_meta('iris_dkim', '-')")
        .expect("none is noted");
    assert!(none < c.find("msg:dkim_sign").unwrap(), "{c}");

    let mut snap = snapshot(true);
    snap.global.default_route = "bulk".into();
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content
            .contains("if _g == nil or _g == '' then _g = 'bulk' end"),
        "{}",
        r.content
    );
}

#[test]
fn the_group_is_noted_before_a_source_is_pinned() {
    let mut snap = snapshot(true);
    snap.global.pinned_pools = vec!["bulk".into()];
    let r = render(&snap).unwrap();
    let c = &r.content;
    let noted = c
        .find("msg:set_meta('iris_group', _g)")
        .expect("the group is noted");
    let pinned = c
        .find("iris_pin_pool(_t, msg:id())")
        .expect("the pool is pinned");
    assert!(noted < pinned, "{c}");
}

#[test]
fn the_facts_follow_the_other_log_fields() {
    let mut snap = snapshot(true);
    snap.global.verp.enabled = true;
    snap.global.suppression_redis_url = "redis://127.0.0.1:6379/0".into();
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content
            .contains(&format!("meta = {{ 'iris_sender', {FACTS} }}")),
        "{}",
        r.content
    );
}

#[test]
fn nothing_changes_while_the_switch_is_off() {
    let off = render(&snapshot(false)).unwrap();
    assert!(!off.content.contains("received_via'"), "{}", off.content);
    assert!(!off.content.contains("iris_dkim"), "{}", off.content);
    assert!(!off.content.contains("log_parameters"), "{}", off.content);
    let json = serde_json::to_string(&snapshot(false)).unwrap();
    assert!(!json.contains("record_message_facts"), "changes revisions");
}

#[test]
fn no_secret_becomes_a_fact() {
    let r = render(&snapshot(true)).unwrap();
    for line in r
        .content
        .lines()
        .filter(|l| l.contains("set_meta('iris_dkim', 'Example"))
    {
        assert!(!line.contains("key"), "{line}");
        assert!(!line.contains(".pem"), "{line}");
    }
}

#[test]
fn the_switch_needs_the_newest_format() {
    assert_eq!(snapshot(true).needed_format(), 7);
    assert!(snapshot(false).needed_format() < 7);
    const { assert!(CURRENT_POLICY_FORMAT >= 7) };
}

#[test]
fn a_change_of_the_switch_restarts_kumomta() {
    let (on, off) = (
        render(&snapshot(true)).unwrap(),
        render(&snapshot(false)).unwrap(),
    );
    assert_ne!(on.init_checksum, off.init_checksum);
}
