//! T118 — secret-leak audit (SC-007). Create every resource that stores a
//! secret with a distinctive plaintext, then sweep the read endpoints and
//! assert none of those plaintexts ever appears in a response body.

use std::io::Write;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::support::Harness;

const SECRETS: &[&str] = &["LEAK-monitoring-pw", "LEAK-injection-pw"];

#[tokio::test]
async fn no_secret_appears_in_any_response() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Monitoring account (encrypted mailbox password).
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/monitoring/accounts",
            Some(&t),
            Some(json!({
                "provider": "gmail", "host": "imap.gmail.com", "username": "leak@example.com",
                "password": "LEAK-monitoring-pw"
            })),
        )
        .await;
    assert_eq!(status, 201);

    // Injection credential (encrypted injection password).
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&t),
            Some(json!({
                "name": "leak", "username": "leak-user", "password": "LEAK-injection-pw"
            })),
        )
        .await;
    assert_eq!(status, 201);

    // DKIM domain (generates + encrypts a private key — the response must not
    // contain a PEM private key body).
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/dkim-domains",
            Some(&t),
            Some(json!({
                "domain": "leak.example.com", "selector": "default"
            })),
        )
        .await;
    assert!(
        status == 201 || status == 200,
        "dkim create status {status}"
    );

    // Sweep read endpoints.
    let endpoints = [
        "/api/v1/monitoring/accounts",
        "/api/v1/injection-credentials",
        "/api/v1/dkim-domains",
    ];
    for ep in endpoints {
        let (status, body) = h.request("GET", ep, Some(&t), None).await;
        assert_eq!(status, 200, "{ep}");
        let raw = body.to_string();
        for secret in SECRETS {
            assert!(!raw.contains(secret), "secret {secret} leaked in {ep}");
        }
        assert!(!raw.contains("PRIVATE KEY"), "private key leaked in {ep}");
        assert!(
            !raw.contains("\"password\""),
            "password field present in {ep}"
        );
    }
}

/// Collects what is logged on this thread.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Spec 010 SC-005: use everything that takes a secret, also in ways that fail.
/// None may appear in a response, the log, the audit entries or the policy. Every
/// change is audited (FR-017).
#[tokio::test]
async fn integration_secrets_stay_secret_and_changes_are_audited() {
    let Some(h) = Harness::setup_with(|s| {
        s.integrations.mail_server_simulated = false;
        s.cloudflare_api_url = "http://127.0.0.1:1".into(); // nothing answers
    })
    .await
    else {
        return;
    };
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::info!("log is captured");

    let t = h.owner_token().await;
    let seen = Mutex::new(String::new());
    let call = |method: &'static str, path: String, body: Option<Value>| {
        let (h, t, seen) = (&h, &t, &seen);
        async move {
            let path = format!("/api/v1{path}");
            let (_, reply) = h.request(method, &path, Some(t), body).await;
            seen.lock().unwrap().push_str(&reply.to_string());
            reply["data"]["id"].as_str().unwrap_or_default().to_string()
        }
    };
    let webhook = json!({ "name": "hook", "kind": "webhook", "target": "http://127.0.0.1:1/x",
        "secret": "LEAK-webhook-secret" });
    let mail = json!({ "name": "mail", "kind": "email", "target": "a@example.com",
        "secret": "LEAK-smtp-password", "config": { "smtp_host": "127.0.0.1", "smtp_port": 1,
        "username": "u", "from": "i@example.com" } });
    let mut refused = mail.clone();
    refused["kind"] = json!("webhook");
    let account = json!({ "provider": "imap", "host": "127.0.0.1", "port": 1,
        "username": "leak@example.com", "password": "LEAK-mailbox-password" });
    let dns = json!({ "name": "cf", "driver": "cloudflare", "api_token": "LEAK-dns-token" });

    let channels = "/notification-channels";
    let hook = call("POST", channels.into(), Some(webhook.clone())).await;
    let smtp = call("POST", channels.into(), Some(mail)).await;
    call("POST", channels.into(), Some(refused)).await;
    call("PUT", format!("{channels}/{hook}"), Some(webhook)).await;
    call("POST", format!("{channels}/{hook}/test"), None).await;
    call("POST", format!("{channels}/{smtp}/test"), None).await;
    call("DELETE", format!("{channels}/{hook}"), None).await;
    let mailbox = call("POST", "/monitoring/accounts".into(), Some(account)).await;
    call(
        "POST",
        format!("/monitoring/accounts/{mailbox}/verify"),
        None,
    )
    .await;
    let provider = call("POST", "/dns-providers".into(), Some(dns)).await;
    call("POST", format!("/dns-providers/{provider}/test"), None).await;
    let acme = json!({ "email": "a@example.com", "directory_url": "https://acme.example/dir" });
    call("PUT", "/acme/account".into(), Some(acme)).await;
    let cert = json!({ "domain": "mx.example.com", "dns_provider_id": provider });
    let cert = call("POST", "/acme/certificates".into(), Some(cert)).await;
    call("POST", format!("/acme/certificates/{cert}/renew"), None).await;
    call("DELETE", format!("/acme/certificates/{cert}"), None).await;
    let login = json!({ "name": "l", "username": "l", "password": "LEAK-injection-password" });
    let login = call("POST", "/injection-credentials".into(), Some(login)).await;
    let password = json!({ "password": "LEAK-new-password" });
    let path = format!("/injection-credentials/{login}");
    call("PUT", format!("{path}/password"), Some(password)).await;
    call(
        "PUT",
        format!("{path}/enabled"),
        Some(json!({ "enabled": false })),
    )
    .await;
    call(
        "POST",
        "/inject".into(),
        Some(json!({ "username": "l", "password": "LEAK-typo" })),
    )
    .await;
    call("DELETE", path, None).await;
    let policy =
        json!({ "table_name": "audit_entries", "compress_after_days": 7, "drop_after_days": 90 });
    call("PUT", "/retention".into(), Some(policy)).await;
    call("POST", "/retention/confirm".into(), None).await;
    for id in [&hook, &smtp, &mailbox, &provider, &cert] {
        assert!(!id.is_empty(), "everything was created");
    }
    let lists = "/notification-channels /monitoring/accounts /dns-providers /acme/account \
                 /acme/certificates /kumo-config/preview /integrations";
    for path in lists.split_whitespace() {
        call("GET", path.into(), None).await;
    }
    let (_, audit) = h
        .request("GET", "/api/v1/audit?page_size=200", Some(&t), None)
        .await;
    let audit = audit.to_string();
    for action in [
        "notification_channel.create",
        "notification_channel.update",
        "notification_channel.test",
        "notification_channel.delete",
        "monitoring_account.create",
        "dns_provider.create",
        "acme_account.save",
        "certificate.request",
        "certificate.renew",
        "certificate.delete",
        "injection_credential.create",
        "injection_credential.set_password",
        "injection_credential.set_enabled",
        "injection_credential.delete",
        "retention.update",
        "retention.confirm",
    ] {
        assert!(
            audit.contains(&format!("\"{action}\"")),
            "{action} is not audited"
        );
    }
    let seen = seen.into_inner().unwrap();
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("log is captured"));
    for (place, text) in [
        ("a response", &seen),
        ("the audit log", &audit),
        ("the log", &log),
    ] {
        for word in ["LEAK-", "PRIVATE KEY", "secret_enc"] {
            assert!(!text.contains(word), "{word} in {place}");
        }
    }
}
