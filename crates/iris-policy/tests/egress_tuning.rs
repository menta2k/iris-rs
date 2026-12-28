//! Spec 004 US2: cluster-wide throttles (SC-003) and egress-path tuning (SC-005)
//! render only when configured; the default render is byte-identical (covered by
//! golden/determinism) and these assert the configured output + lint-clean Lua.

use iris_core::snapshot::{EgressPathTuning, ResolvedGlobalSettings, ShapingSettings};
use iris_core::ConfigSnapshot;
use iris_policy::render;

#[test]
fn shaping_automation_owns_path_config_when_enabled() {
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            shaping: ShapingSettings {
                enabled: true,
                files: vec!["/opt/kumomta/etc/shaping.toml".into()],
                tsa_url: "http://127.0.0.1:8008".into(),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content.contains("shaping:setup_with_automation"),
        "setup:\n{}",
        r.content
    );
    assert!(
        r.content.contains("'/opt/kumomta/etc/shaping.toml'"),
        "file:\n{}",
        r.content
    );
    assert!(
        r.content.contains("publish = { 'http://127.0.0.1:8008' }"),
        "publish:\n{}",
        r.content
    );
    assert!(
        r.content.find("local iris_shaper") < r.content.find("iris_shaper:setup_publish()"),
        "init publish:\n{}",
        r.content
    );
    assert!(
        r.content
            .contains("kumo.on('get_egress_path_config', iris_shaper.get_egress_path_config)"),
        "shaper owns handler:\n{}",
        r.content
    );
    // The manual handler must NOT also be registered (would conflict).
    assert!(
        !r.content.contains("local domain_tls = nil"),
        "manual path handler must be suppressed under shaping:\n{}",
        r.content
    );
}

#[test]
fn shaping_disabled_keeps_manual_handler() {
    let r = render(&ConfigSnapshot::default()).unwrap();
    assert!(!r.content.contains("setup_with_automation"));
    assert!(!r.content.contains("iris_shaper"));
    // The manual get_egress_path_config is present by default.
    assert!(r.content.contains("local domain_tls = nil"));
}

#[test]
fn cluster_throttles_render_only_when_enabled_and_redis_present() {
    // Enabled + redis seed → configure_redis_throttles emitted.
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            suppression_redis_url: "redis://127.0.0.1:6379/0".into(),
            suppression_redis_cluster: true,
            cluster_throttles: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content.contains("kumo.configure_redis_throttles"),
        "expected throttle config:\n{}",
        r.content
    );
    assert!(
        r.content.contains("cluster = true"),
        "cluster flag:\n{}",
        r.content
    );

    // Flag on but no redis seed → nothing (needs the shared backend).
    let no_redis = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            cluster_throttles: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let r2 = render(&no_redis).unwrap();
    assert!(!r2.content.contains("configure_redis_throttles"));
}

#[test]
fn path_tuning_renders_set_fields_only() {
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            path_tuning: EgressPathTuning {
                max_connections_per_source: 32,
                connect_timeout: "20s".into(),
                greeting_timeout: "30s".into(), // renders as banner_timeout
                data_timeout: "90s".into(),
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content.contains("connection_limit = 32"),
        "conn limit:\n{}",
        r.content
    );
    assert!(
        r.content.contains("connect_timeout = '20s'"),
        "connect:\n{}",
        r.content
    );
    // greeting_timeout maps to kumod's banner_timeout (verified against the docs).
    assert!(
        r.content.contains("banner_timeout = '30s'"),
        "banner:\n{}",
        r.content
    );
    assert!(
        r.content.contains("data_timeout = '90s'"),
        "data:\n{}",
        r.content
    );
    // Unset fields do not appear.
    assert!(
        !r.content.contains("idle_timeout"),
        "idle unset:\n{}",
        r.content
    );
    assert!(
        !r.content.contains("rcpt_to_timeout"),
        "rcpt unset:\n{}",
        r.content
    );
}

#[test]
fn source_pinning_renders_only_for_named_pools() {
    use iris_core::entity::{VmtaGroup, VmtaGroupMember};
    use uuid::Uuid;

    let group = VmtaGroup {
        id: Uuid::nil(),
        name: "bulk".into(),
        enabled: true,
        members: vec![
            VmtaGroupMember {
                vmta_id: Uuid::nil(),
                vmta_name: "ip-a".into(),
                weight: 1,
            },
            VmtaGroupMember {
                vmta_id: Uuid::nil(),
                vmta_name: "ip-b".into(),
                weight: 3,
            },
        ],
    };
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            pinned_pools: vec!["bulk".into()],
            ..Default::default()
        },
        vmta_groups: vec![group],
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content.contains("IRIS_PIN_POOLS['bulk']"),
        "pin table:\n{}",
        r.content
    );
    assert!(
        r.content.contains("iris_pin_hash"),
        "hash fn:\n{}",
        r.content
    );
    assert!(
        r.content.contains("iris_pin_pool(_t, msg:id())"),
        "hook rewrite:\n{}",
        r.content
    );
    assert!(
        r.content.contains("'%-pin%-'") || r.content.contains("%-pin%-"),
        "decode:\n{}",
        r.content
    );
    assert!(
        r.content
            .contains("{ name = 'ip-a', weight = 1 },{ name = 'ip-b', weight = 3 },"),
        "weighted entries:\n{}",
        r.content
    );
    // A source that was disabled after the message was queued has no address any more.
    assert!(r.content.contains(
        "if not _w then return kumo.make_egress_pool { name = pool_name, entries = IRIS_PIN_POOLS[_base] } end"
    ));
}

#[test]
fn no_pinning_when_pool_not_listed() {
    use iris_core::entity::{VmtaGroup, VmtaGroupMember};
    use uuid::Uuid;
    // vmta_groups present but none pinned → no pin block at all.
    let snap = ConfigSnapshot {
        vmta_groups: vec![VmtaGroup {
            id: Uuid::nil(),
            name: "bulk".into(),
            enabled: true,
            members: vec![VmtaGroupMember {
                vmta_id: Uuid::nil(),
                vmta_name: "ip-a".into(),
                weight: 1,
            }],
        }],
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid());
    assert!(!r.content.contains("IRIS_PIN_POOLS"));
    assert!(!r.content.contains("iris_pin_pool"));
}

#[test]
fn unconfigured_tuning_emits_nothing() {
    let r = render(&ConfigSnapshot::default()).unwrap();
    assert!(!r.content.contains("configure_redis_throttles"));
    assert!(!r.content.contains("connection_limit"));
    assert!(!r.content.contains("banner_timeout"));
    assert!(!r.content.contains("IRIS_PIN_POOLS"));
    assert!(!r.content.contains("iris_pin_pool"));
    // The default egress path keeps its exact single-field form.
    assert!(r
        .content
        .contains("enable_tls = domain_tls or 'Opportunistic' }"));
}

/// Without this, mail from a VMTA was announced with the name of the machine.
#[test]
fn a_vmta_keeps_its_name_under_shaping() {
    let mut snap = ConfigSnapshot {
        vmtas: vec![iris_core::entity::Vmta {
            name: "v1".into(),
            ip_address: "192.0.2.1".into(),
            ehlo_domain: "mx1.example.com".into(),
            enabled: true,
            id: uuid::Uuid::nil(),
            tls_mode: "opportunistic".into(),
            egress_identity: None,
            proxy_server: None,
            owner_node: None,
        }],
        ..Default::default()
    };
    let source = |snap: &ConfigSnapshot| {
        let r = render(snap).unwrap();
        assert!(r.is_valid(), "{:?}", r.lint_issues);
        let (_, rest) = r.content.split_once("kumo.make_egress_source {").unwrap();
        rest.split_once('}').unwrap().0.to_string()
    };
    assert!(!source(&snap).contains("ehlo_domain"), "the path has it");
    snap.global.shaping.enabled = true;
    assert!(source(&snap).contains("ehlo_domain = 'mx1.example.com'"));
}
