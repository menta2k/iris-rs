//! Suppression-gate rendering: when a suppression Valkey URL is configured the
//! generated policy must read iris's `suppress:<address>` keys and reject
//! suppressed recipients; with no URL the gate must not render at all.

use iris_core::snapshot::ResolvedGlobalSettings;
use iris_core::ConfigSnapshot;
use iris_policy::render;

#[test]
fn renders_suppression_gate_when_redis_configured() {
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            suppression_redis_url: "redis://127.0.0.1:6379/0".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(
        rendered.is_valid(),
        "rendered policy must lint clean; issues: {:?}",
        rendered.lint_issues
    );
    let c = rendered.content;
    // Reads iris's own key scheme on the configured Valkey, memoized.
    assert!(
        c.contains("'EXISTS', 'suppress:' .. string.lower(recipient)"),
        "expected an EXISTS lookup against the suppress:<address> key:\n{c}"
    );
    assert!(
        c.contains("redis://127.0.0.1:6379/0"),
        "expected the configured Valkey URL:\n{c}"
    );
    assert!(
        c.contains("kumo.memoize"),
        "lookup should be memoized:\n{c}"
    );
    // Rejects suppressed recipients, but only for outbound/relay mail.
    assert!(
        c.contains("iris_is_suppressed(msg:recipient().email)")
            && c.contains("kumo.reject(550, '5.7.1 recipient is suppressed')"),
        "expected a 550 reject for suppressed recipients:\n{c}"
    );
    assert!(
        c.contains("msg:get_meta('iris_route_kind') == nil"),
        "the gate must skip inbound-routed mail:\n{c}"
    );
}

#[test]
fn no_suppression_block_without_redis_url() {
    // Default snapshot: no suppression Valkey configured.
    let c = render(&ConfigSnapshot::default()).unwrap().content;
    assert!(
        !c.contains("iris_is_suppressed") && !c.contains("recipient is suppressed"),
        "no suppression URL must render no suppression gate:\n{c}"
    );
}

#[test]
fn cluster_flag_renders_cluster_true() {
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            suppression_redis_url: "redis://10.0.0.1:6379".into(),
            suppression_redis_cluster: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let c = render(&snap).unwrap().content;
    assert!(
        c.contains("cluster = true"),
        "cluster mode must render cluster = true on redis.open:\n{c}"
    );
}
