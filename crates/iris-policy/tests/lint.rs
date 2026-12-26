//! T049 — the Lua lint gate (spec SC-005): valid renders pass, invalid Lua is
//! rejected.

use iris_core::entity::Vmta;
use iris_core::ConfigSnapshot;
use iris_policy::{lint, render};
use uuid::Uuid;

#[test]
fn rendered_policy_is_valid_lua() {
    let snap = ConfigSnapshot {
        vmtas: vec![Vmta {
            id: Uuid::new_v4(),
            name: "vmta-1".into(),
            ip_address: "10.0.0.5".into(),
            ehlo_domain: "mail.example.com".into(),
            tls_mode: "Opportunistic".into(),
            egress_identity: None,
            proxy_server: None,
            owner_node: None,
            enabled: true,
        }],
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(
        rendered.is_valid(),
        "rendered policy must be valid Lua; issues: {:?}",
        rendered.lint_issues
    );
    assert!(rendered.lint_issues.is_empty());
}

#[test]
fn empty_snapshot_still_valid() {
    let rendered = render(&ConfigSnapshot::default()).unwrap();
    assert!(rendered.is_valid(), "issues: {:?}", rendered.lint_issues);
}

#[test]
fn lint_rejects_broken_lua() {
    let issues = lint("kumo.on('init', function() return end"); // missing `end)`
    assert!(
        !issues.is_empty(),
        "syntactically invalid Lua must produce issues"
    );
}

#[test]
fn lint_accepts_valid_lua() {
    let issues = lint("local x = 1\nreturn x\n");
    assert!(
        issues.is_empty(),
        "valid Lua must lint clean, got {issues:?}"
    );
}
