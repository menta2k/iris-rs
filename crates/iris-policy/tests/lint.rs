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

/// A VMTA address with a mask makes KumoMTA refuse its groups, so the Apply is blocked.
#[test]
fn an_address_with_a_mask_blocks_the_apply_and_says_which_vmta() {
    let vmta = |name: &str, ip: &str, enabled: bool| Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: "mail.example.com".into(),
        tls_mode: "Opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: None,
        enabled,
    };
    let snap = ConfigSnapshot {
        vmtas: vec![
            vmta("good", "203.0.113.4", true),
            vmta("masked", "203.0.113.5/25", true),
            vmta("off", "203.0.113.6/25", false),
        ],
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(!rendered.is_valid());
    assert_eq!(rendered.lint_issues.len(), 1, "{:?}", rendered.lint_issues);
    let issue = &rendered.lint_issues[0];
    assert!(
        issue.contains("VMTA masked") && issue.contains("203.0.113.5/25"),
        "{issue}"
    );
}
