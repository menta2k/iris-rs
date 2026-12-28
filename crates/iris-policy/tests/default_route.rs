//! Spec 027: mail that no routing rule matches.

mod support;

use std::sync::Arc;

use iris_core::entity::{Vmta, VmtaGroup, VmtaGroupMember};
use iris_core::ConfigCatalog;
use iris_policy::PolicyService;
use support::{FakeAudit, FakeCatalog, FakeState, RecordingMta};
use uuid::Uuid;

fn vmta(n: u128, enabled: bool) -> Vmta {
    Vmta {
        id: Uuid::from_u128(n),
        name: format!("node-{n}"),
        ip_address: format!("192.0.2.{n}"),
        ehlo_domain: format!("mx{n}.example.net"),
        tls_mode: "opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: None,
        enabled,
    }
}

/// `node-3` is disabled. The group `all` has all three, `off` is disabled, `dead` has only `node-3`.
fn catalog(default_route: &str) -> ConfigCatalog {
    let group = |n: u128, name: &str, enabled, members: &[u128]| VmtaGroup {
        id: Uuid::from_u128(n),
        name: name.into(),
        enabled,
        members: members
            .iter()
            .map(|m| VmtaGroupMember {
                vmta_id: Uuid::from_u128(*m),
                vmta_name: format!("node-{m}"),
                weight: 1,
            })
            .collect(),
    };
    ConfigCatalog {
        vmtas: vec![vmta(1, true), vmta(2, true), vmta(3, false)],
        vmta_groups: vec![
            group(11, "all", true, &[1, 2, 3]),
            group(12, "off", false, &[1]),
            group(13, "dead", true, &[3]),
        ],
        default_route: default_route.into(),
        ..Default::default()
    }
}

fn service(catalog: ConfigCatalog) -> PolicyService {
    PolicyService::new(
        Arc::new(FakeCatalog::with(catalog)),
        Arc::new(FakeState::default()),
        Arc::new(FakeAudit::default()),
        Arc::new(RecordingMta::default()),
    )
}

async fn policy(default_route: &str) -> String {
    let pending = service(catalog(default_route)).pending().await.unwrap();
    assert!(
        pending.policy.is_valid(),
        "{:?}",
        pending.policy.lint_issues
    );
    pending.policy.content
}

#[tokio::test]
async fn a_vmta_or_a_group_takes_what_no_rule_matches() {
    let one = policy("node-1").await;
    assert!(one.contains("egress_pool = (tenant ~= nil and tenant ~= '' and tenant or 'node-1'),"));
    assert!(one.contains("if pool_name == 'node-1' then"));
    let group = policy("all").await;
    assert!(group.contains("tenant or 'all'),"));
    assert!(!group.contains("if pool_name == 'node-1' then"));
}

#[tokio::test]
async fn a_route_that_cannot_send_is_left_out_and_named() {
    let without = policy("").await;
    for (name, reason) in [
        ("node-3", "the VMTA node-3 is disabled"),
        ("off", "the VMTA group off is disabled"),
        ("dead", "the VMTA group dead has no enabled VMTA"),
        ("gone", "there is no VMTA or VMTA group gone"),
    ] {
        assert_eq!(policy(name).await, without, "{name}");
        let problem = service(catalog(name))
            .default_route_problem()
            .await
            .unwrap();
        assert_eq!(problem.as_deref(), Some(reason));
    }
    for name in ["", "all", "node-1"] {
        let problem = service(catalog(name))
            .default_route_problem()
            .await
            .unwrap();
        assert_eq!(problem, None, "{name}");
    }
}

/// It has no address in the policy, so its share left from the address of the machine.
#[tokio::test]
async fn a_disabled_vmta_gets_no_share_of_its_group() {
    let policy = policy("all").await;
    assert!(policy.contains("{ name = 'node-1', weight = 1 }"));
    assert!(!policy.contains("node-3"), "{policy}");
}
