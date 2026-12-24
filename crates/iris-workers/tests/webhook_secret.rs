//! Spec 004 US4 (T033) — `WebhookSecretMaterializer`: decrypts each enabled signed
//! webhook route's stored secret and writes a 0600 env file keyed
//! `IRIS_WEBHOOK_SECRET_<n>`, where `<n>` is the route's position in the snapshot's
//! `inbound_routes` list — exactly the index the policy template emits
//! (`loop.index0`). This test pins that index alignment, which is the correctness
//! contract between the materializer and the renderer.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::entity::InboundRoute;
use iris_core::repo::NewInboundRoute;
use iris_core::snapshot::InboundRouteEntry;
use iris_core::{ConfigSnapshot, DomainResult, InboundRepository};
use iris_secrets::Cipher;
use iris_workers::WebhookSecretMaterializer;
use uuid::Uuid;

fn cipher() -> Cipher {
    Cipher::from_bytes(&[7u8; 32]).unwrap()
}

/// A fake inbound repo that only answers `webhook_signing_material`.
struct FakeInbound {
    material: Vec<(String, String)>,
}

#[async_trait]
impl InboundRepository for FakeInbound {
    async fn list(&self) -> DomainResult<Vec<InboundRoute>> {
        Ok(vec![])
    }
    async fn create(&self, _n: NewInboundRoute) -> DomainResult<InboundRoute> {
        unreachable!()
    }
    async fn update(&self, _id: Uuid, _n: NewInboundRoute) -> DomainResult<InboundRoute> {
        unreachable!()
    }
    async fn delete(&self, _id: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn route_for(&self, _domain: &str) -> DomainResult<Option<InboundRoute>> {
        Ok(None)
    }
    async fn webhook_signing_material(&self) -> DomainResult<Vec<(String, String)>> {
        Ok(self.material.clone())
    }
}

fn route(domain: &str, kind: &str, webhook_sign: bool) -> InboundRouteEntry {
    InboundRouteEntry {
        domain: domain.into(),
        kind: kind.into(),
        destination: if kind == "webhook" {
            "https://app.example/hook".into()
        } else {
            "/var/mail".into()
        },
        spam_scan: "off".into(),
        webhook_sign,
        match_kind: "domain".into(),
    }
}

fn snapshot(routes: Vec<InboundRouteEntry>) -> ConfigSnapshot {
    ConfigSnapshot {
        inbound_routes: routes,
        ..Default::default()
    }
}

async fn materialize_to(
    mat: &WebhookSecretMaterializer,
    snap: &ConfigSnapshot,
) -> DomainResult<()> {
    use iris_workers::SecretMaterializer;
    mat.materialize(snap).await
}

#[tokio::test]
async fn env_var_index_matches_route_position_in_snapshot() {
    let c = cipher();
    // Two signed webhook routes at snapshot positions 1 and 3; a maildir at 0 and an
    // UNSIGNED webhook at 2 must not produce entries. The env-var index must be the
    // position in inbound_routes (1 and 3), not a dense 0,1 over webhooks.
    let material = vec![
        (
            "hook-a.example".to_string(),
            c.encrypt_str("secret-A").unwrap(),
        ),
        (
            "hook-b.example".to_string(),
            c.encrypt_str("secret-B").unwrap(),
        ),
    ];
    let snap = snapshot(vec![
        route("mail.example", "maildir", false),  // index 0
        route("hook-a.example", "webhook", true), // index 1 -> IRIS_WEBHOOK_SECRET_1
        route("plain.example", "webhook", false), // index 2 (unsigned -> skipped)
        route("hook-b.example", "webhook", true), // index 3 -> IRIS_WEBHOOK_SECRET_3
    ]);

    let dir = std::env::temp_dir().join(format!("iris-hook-{}-{}", std::process::id(), line!()));
    let path = dir.join("webhook.env");
    let mat = WebhookSecretMaterializer::new(
        Arc::new(FakeInbound { material }),
        c,
        path.to_string_lossy().to_string(),
    );
    materialize_to(&mat, &snap).await.expect("materialize");

    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk, "IRIS_WEBHOOK_SECRET_1=secret-A\nIRIS_WEBHOOK_SECRET_3=secret-B\n",
        "env-var index must equal the route's position in inbound_routes"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn empty_path_is_a_noop() {
    let c = cipher();
    let mat = WebhookSecretMaterializer::new(
        Arc::new(FakeInbound { material: vec![] }),
        c,
        String::new(),
    );
    // No path configured -> nothing written, no error.
    materialize_to(&mat, &snapshot(vec![route("h.example", "webhook", true)]))
        .await
        .expect("noop");
}

#[tokio::test]
async fn no_signed_webhooks_writes_nothing() {
    let c = cipher();
    let dir = std::env::temp_dir().join(format!("iris-hook-{}-{}", std::process::id(), line!()));
    let path = dir.join("webhook.env");
    let mat = WebhookSecretMaterializer::new(
        Arc::new(FakeInbound { material: vec![] }),
        c,
        path.to_string_lossy().to_string(),
    );
    materialize_to(
        &mat,
        &snapshot(vec![route("mail.example", "maildir", false)]),
    )
    .await
    .expect("noop");
    assert!(
        !path.exists(),
        "no env file when there are no signed webhooks"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn missing_secret_for_signed_route_aborts() {
    let c = cipher();
    // Snapshot has a signed webhook route but the repo has no secret for it -> the
    // adopt must abort rather than activate a policy whose env is incomplete.
    let dir = std::env::temp_dir().join(format!("iris-hook-{}-{}", std::process::id(), line!()));
    let path = dir.join("webhook.env");
    let mat = WebhookSecretMaterializer::new(
        Arc::new(FakeInbound { material: vec![] }),
        c,
        path.to_string_lossy().to_string(),
    );
    let res = materialize_to(
        &mat,
        &snapshot(vec![route("hook.example", "webhook", true)]),
    )
    .await;
    assert!(res.is_err(), "missing secret for a signed route must error");
    assert!(!path.exists(), "no partial env file on error");
    std::fs::remove_dir_all(&dir).ok();
}
