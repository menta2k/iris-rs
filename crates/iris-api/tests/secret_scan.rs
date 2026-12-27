//! Spec 010 SC-005: no secret leaves through a response, the log, the audit entries or
//! the policy. In a binary of its own, because other tests running at the same time
//! switch off parts of the log for this one.

mod support;

use std::io::Write;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use support::Harness;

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

/// The secrets as they are in the database.
async fn stored_secrets(h: &Harness) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT password FROM monitoring_accounts UNION ALL SELECT config_enc FROM dns_providers
         UNION ALL SELECT secret_enc FROM notification_channels WHERE secret_enc IS NOT NULL",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap()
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
    assert!(
        log.contains("sqlx::query") && log.contains("INSERT INTO dns_providers"),
        "the log is captured, with the SQL"
    );
    let stored = stored_secrets(&h).await;
    assert!(stored.len() >= 3, "{} stored secrets", stored.len());
    for (place, text) in [
        ("a response", &seen),
        ("the audit log", &audit),
        ("the log", &log),
    ] {
        for word in ["LEAK-", "PRIVATE KEY"] {
            assert!(!text.contains(word), "{word} in {place}");
        }
        for encrypted in &stored {
            assert!(!text.contains(encrypted), "an encrypted secret in {place}");
        }
    }
    // The log has the names of columns, in SQL. Nothing else may.
    assert!(!seen.contains("secret_enc") && !audit.contains("secret_enc"));
}
