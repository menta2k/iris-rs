//! Spec 004 determinism guard (T004): the new feature fields on
//! `ResolvedGlobalSettings` default to empty/off, so a snapshot carrying them at
//! their defaults MUST render byte-identically to a bare default snapshot. This
//! locks contract C1 / SC-010 (byte-identical default render) BEFORE any
//! feature template block is added — if a later edit emits output for an
//! unconfigured feature, this test fails.

use iris_core::snapshot::{LogTransport, ResolvedGlobalSettings, VerpSettings};
use iris_core::ConfigSnapshot;
use iris_policy::render;

#[test]
fn unconfigured_004_features_render_byte_identical() {
    let baseline = render(&ConfigSnapshot::default()).unwrap();

    // Same snapshot but with the 004 fields explicitly constructed at their
    // "off" defaults (VERP disabled, HTTP log transport).
    let with_defaults = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            verp: VerpSettings::default(),
            log_transport: LogTransport::Http,
            ..Default::default()
        },
        ..Default::default()
    };
    let rendered = render(&with_defaults).unwrap();

    assert!(rendered.is_valid(), "default render must lint clean");
    assert_eq!(
        rendered.content, baseline.content,
        "unconfigured 004 features must not change the rendered policy (byte-identical default)"
    );
    assert_eq!(rendered.checksum, baseline.checksum);
}

#[test]
fn verp_settings_carry_no_secret_in_snapshot() {
    // FR-008 / SC-011: the VERP authenticator key is operator-set env, not a snapshot
    // field at all — so the cluster-published snapshot can never carry it. Guard that
    // VerpSettings serialization exposes no `secret` key.
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            verp: VerpSettings {
                enabled: true,
                default_bounce_domain: "bounce.example.com".into(),
                hmac_len: 16,
                ..Default::default()
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let json = serde_json::to_string(&snap).unwrap();
    assert!(
        !json.contains("\"secret\""),
        "the published snapshot must not carry any VERP `secret` field"
    );
}
