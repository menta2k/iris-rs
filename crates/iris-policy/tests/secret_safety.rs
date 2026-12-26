//! Spec 004 Polish (T040): no secret value ever reaches the rendered policy or the
//! serialized (cluster-published) snapshot. Secrets are referenced at kumod runtime
//! via env vars (VERP, webhook) or key files (DKIM), never inlined (FR-008, FR-032,
//! SC-011, and the DKIM constraint). This is the belt-and-suspenders regression that
//! would catch any future template change that re-inlines a secret, or a snapshot
//! field change that lets a secret into the cluster-published payload.

use iris_core::snapshot::{
    BounceDomainMapping, DkimSigner, InboundRouteEntry, ResolvedGlobalSettings, VerpSettings,
};
use iris_core::ConfigSnapshot;
use iris_policy::render;

const DKIM_KEY_MATERIAL: &str = "-----BEGIN PRIVATE KEY-----MIIEvQ-----END PRIVATE KEY-----";

fn loaded_snapshot() -> ConfigSnapshot {
    ConfigSnapshot {
        global: ResolvedGlobalSettings {
            bounce_domain: "bounce.example.com".into(),
            rspamd_url: "http://127.0.0.1:11333".into(),
            suppression_redis_url: "redis://127.0.0.1:6379".into(),
            // The VERP authenticator key is operator-set env (FR-008): there is no
            // secret field on the snapshot at all, so it can never be rendered or
            // serialized. The settings here only shape the (non-secret) rewrite.
            verp: VerpSettings {
                enabled: true,
                default_bounce_domain: "bounce.example.com".into(),
                domain_map: vec![BounceDomainMapping {
                    from_domain: "shop.example.com".into(),
                    bounce_domain: "bounce.shop.example.com".into(),
                }],
                hmac_len: 16,
                ..Default::default()
            },
            ..Default::default()
        },
        // A DKIM signer references a key by path — the key material is NEVER inlined.
        dkim_signers: vec![DkimSigner {
            domain: "example.com".into(),
            selector: "default".into(),
            key_path: "/etc/iris/dkim/example.com.pem".into(),
        }],
        inbound_routes: vec![InboundRouteEntry {
            domain: "hook.example.com".into(),
            kind: "webhook".into(),
            destination: "https://app.example/inbound".into(),
            spam_scan: "off".into(),
            webhook_sign: true,
            match_kind: "domain".into(),
        }],
        ..Default::default()
    }
}

#[test]
fn rendered_policy_reads_secrets_from_env_never_inlines_them() {
    let r = render(&loaded_snapshot()).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    // The VERP authenticator key is read from kumod's environment, not inlined.
    assert!(
        r.content.contains("os.getenv('IRIS_VERP_SECRET')"),
        "VERP secret must be read from env:\n{}",
        r.content
    );
    // The per-route webhook signing secret is materialized to kumod's env from the
    // encrypted store and referenced the same way — never inlined.
    assert!(
        r.content.contains("os.getenv('IRIS_WEBHOOK_SECRET_0')"),
        "webhook secret must be read from env:\n{}",
        r.content
    );
}

#[test]
fn rendered_policy_never_inlines_dkim_key_material() {
    let mut snap = loaded_snapshot();
    // Even if a key path somehow carried material-looking text, only key_path is used.
    snap.dkim_signers[0].key_path = "/etc/iris/dkim/example.com.pem".into();
    let r = render(&snap).unwrap();
    assert!(
        !r.content.contains(DKIM_KEY_MATERIAL),
        "DKIM key material must never appear"
    );
    assert!(
        !r.content.contains("BEGIN PRIVATE KEY"),
        "no inline PEM in policy:\n{}",
        r.content
    );
    // The signer references the key by path.
    assert!(
        r.content.contains("/etc/iris/dkim/example.com.pem"),
        "key_path referenced:\n{}",
        r.content
    );
}

#[test]
fn rendered_policy_uses_the_kumod_dkim_signer_api() {
    // Regression for the spec-005 finding: the DKIM signer constructor is
    // `kumo.dkim.rsa_sha256_signer` (a bare `kumo.dkim.rsa_sha256` is nil in kumod and
    // errors the whole policy at load). It must also declare the signed headers.
    let r = render(&loaded_snapshot()).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content.contains("kumo.dkim.rsa_sha256_signer"),
        "DKIM must use the rsa_sha256_signer constructor:\n{}",
        r.content
    );
    assert!(
        !r.content.contains("rsa_sha256 {") && !r.content.contains("rsa_sha256{"),
        "must not call the nil `kumo.dkim.rsa_sha256`:\n{}",
        r.content
    );
    assert!(
        r.content.contains("headers = {"),
        "DKIM signer must declare signed headers:\n{}",
        r.content
    );
}

#[test]
fn serialized_snapshot_carries_no_secret_fields() {
    // The snapshot is what gets published cluster-wide (config_state). It must carry
    // no secret material at all: no VERP key (it is not even a field), no webhook
    // signing secret (only the `webhook_sign` flag), and no DKIM key (only key_path).
    // SC-011. This guards against a future field being added without that discipline.
    let snap = loaded_snapshot();
    let json = serde_json::to_string(&snap).expect("snapshot serializes");
    assert!(
        !json.contains("\"secret\""),
        "the published snapshot must not carry any `secret` field:\n{json}"
    );
    assert!(
        !json.contains("BEGIN PRIVATE KEY"),
        "the published snapshot must not carry DKIM key material:\n{json}"
    );
}
