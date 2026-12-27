//! Spec 004 US1: the generated policy rewrites the envelope return-path to a
//! verifiable VERP address, accepts the configured bounce domains, and captures
//! returning bounces to the stream the `dsn` worker drains — all only when VERP
//! is enabled (and the iris redis seed is set). Disabled => nothing renders.

use iris_core::snapshot::{BounceDomainMapping, ResolvedGlobalSettings, VerpSettings};
use iris_core::ConfigSnapshot;
use iris_policy::render;

fn verp_snapshot() -> ConfigSnapshot {
    ConfigSnapshot {
        global: ResolvedGlobalSettings {
            // The DSN capture reuses the iris redis seed.
            suppression_redis_url: "redis://127.0.0.1:6379/0".into(),
            verp: VerpSettings {
                enabled: true,
                default_bounce_domain: "bounce.kumo.example.com".into(),
                domain_map: vec![BounceDomainMapping {
                    from_domain: "cars.bg".into(),
                    bounce_domain: "bounce.kumo.cars.bg".into(),
                }],
                hmac_len: 16,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn renders_verp_block_when_enabled() {
    let rendered = render(&verp_snapshot()).unwrap();
    assert!(
        rendered.is_valid(),
        "VERP policy must lint clean; issues: {:?}",
        rendered.lint_issues
    );
    let c = &rendered.content;

    // The authenticator is computed with kumo.digest.hmac_sha256 and the sender rewritten.
    assert!(
        c.contains("kumo.digest.hmac_sha256"),
        "expected HMAC call:\n{c}"
    );
    assert!(
        c.contains("msg:set_sender"),
        "expected envelope rewrite:\n{c}"
    );
    assert!(
        c.contains("b+%s.%s@%s"),
        "expected the b+<hmac>.<msgid>@<domain> shape:\n{c}"
    );
    // Default + per-from-domain mapping are rendered.
    assert!(
        c.contains("bounce.kumo.example.com"),
        "default bounce domain:\n{c}"
    );
    assert!(
        c.contains("IRIS_BOUNCE_BY_FROM['cars.bg'] = 'bounce.kumo.cars.bg'"),
        "per-from-domain override:\n{c}"
    );
    // Bounce domains are accepted for relay and captured.
    assert!(
        c.contains("kumo.on('get_listener_domain'"),
        "listener accept:\n{c}"
    );
    assert!(
        c.contains("make_listener_domain { relay_to = true }"),
        "relay_to:\n{c}"
    );
    assert!(
        c.contains("constructor = 'make.iris_dsn'"),
        "DSN capture queue:\n{c}"
    );
    assert!(
        c.contains("'verp', (rcpt and rcpt.email) or '', 'raw', message:get_data()"),
        "DSN XADD uses iris's verp/raw stream fields:\n{c}"
    );
    // Rewrite is guarded to outbound/relay mail only.
    assert!(
        c.contains("if msg:get_meta('iris_route_kind') == nil then iris_verp_rewrite(msg) end"),
        "rewrite must be outbound-only:\n{c}"
    );
    // The secret is NOT visible as inline plaintext anywhere unexpected — it is a
    // render-time literal here (policy file), but must never be the snapshot (see
    // feature_gating.rs). It does appear in the policy as the key material by design.
    assert!(
        c.contains("key_data = IRIS_VERP_SECRET"),
        "secret referenced by local:\n{c}"
    );
}

#[test]
fn no_verp_block_when_disabled() {
    let baseline = render(&ConfigSnapshot::default()).unwrap();
    // VERP off but redis configured: still nothing VERP renders.
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            suppression_redis_url: "redis://127.0.0.1:6379/0".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(rendered.is_valid());
    assert!(!rendered.content.contains("iris_verp_rewrite"));
    assert!(!rendered.content.contains("make.iris_dsn"));
    assert!(!rendered.content.contains("get_listener_domain"));
    // And with neither configured, identical to the bare default.
    assert!(!baseline.content.contains("iris_verp_rewrite"));
}

/// Spec 012: the mail log names the sender, not the signed return address.
#[test]
fn log_records_carry_the_original_sender() {
    let mut on = verp_snapshot();
    on.global.log_hook_url = "http://iris:8080/log".into();
    let mut off = on.clone();
    off.global.verp.enabled = false;
    let (on, off) = (render(&on).unwrap(), render(&off).unwrap());
    assert!(on.is_valid(), "{:?}", on.lint_issues);
    let kept = on.content.find("msg:set_meta('iris_sender'").unwrap();
    assert!(kept < on.content.find("msg:set_sender(").unwrap());
    assert!(on.content.contains("meta = { 'iris_sender' }"));
    assert!(!off.content.contains("iris_sender"));
    assert_ne!(on.init_checksum, off.init_checksum, "needs a restart");
}
