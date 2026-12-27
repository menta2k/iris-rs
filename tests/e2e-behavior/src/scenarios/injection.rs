//! `inject-delivers` (spec 010 US1): what the injection API reports is what KumoMTA did.

use std::time::Duration;

use anyhow::{ensure, Context};
use serde_json::{json, Value};

use crate::provider::{EnvironmentProvider, Observation, ObserveQuery};

fn id_of(created: &Value) -> anyhow::Result<String> {
    let id = created["data"]["id"].as_str().context("reply has no id")?;
    Ok(id.to_string())
}

/// A message that Iris accepts is DKIM signed, leaves through the routed source and
/// arrives. A suppressed recipient is named as rejected, and a `From` domain that the
/// listener does not allow is an error. Needs a stack where Iris authenticates at the
/// submission listener (`IRIS_INJECTION_SMTP_AUTH`).
pub(super) fn inject_delivers(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let domain = format!("inject-{nonce}.test");
    let user = format!("inject-{nonce}");
    let suppressed = format!("suppressed-{nonce}@sink.test");

    let listeners = p.iris_get(0, "/listeners")?;
    let original = listeners["data"]
        .as_array()
        .and_then(|all| all.iter().find(|l| l["port"] == 2525))
        .cloned()
        .context("no submission listener on port 2525")?;
    let listener = format!("/listeners/{}", original["id"].as_str().context("no id")?);
    let mut strict = original.clone();
    for (key, value) in [
        ("tls_enabled", json!(true)),
        ("tls_cert_path", json!("/certs/listener.crt")),
        ("tls_key_path", json!("/certs/listener.key")),
        ("require_auth", json!(true)),
        ("allowed_from_domains", json!([domain])),
    ] {
        strict[key] = value;
    }

    let credential = id_of(&p.iris_post(
        0,
        "/injection-credentials",
        json!({ "name": user, "username": user, "password": "e2e-pw", "max_recipients": 10 }),
    )?)?;
    let suppression = id_of(&p.iris_post(
        0,
        "/suppressions",
        json!({ "address": suppressed, "reason": "e2e" }),
    )?)?;
    p.iris_post(0, "/dkim-domains", json!({ "domain": domain }))?;
    p.iris_patch(0, &listener, strict)?;

    let result = p
        .apply_and_reload(0)
        .and_then(|()| p.restart(0))
        .map_err(Into::into)
        .and_then(|()| check(p, &user, &domain, &suppressed));

    let _ = p.iris_patch(0, &listener, original);
    let _ = p.iris_delete(0, &format!("/injection-credentials/{credential}"));
    let _ = p.iris_delete(0, &format!("/suppressions/{suppression}"));
    let _ = p.apply_and_reload(0);
    let _ = p.restart(0);
    result
}

fn check(
    p: &dyn EnvironmentProvider,
    user: &str,
    domain: &str,
    suppressed: &str,
) -> anyhow::Result<()> {
    let to = format!("{user}@sink.test");
    let inject = |from: &str, recipients: &[&str]| {
        p.iris_post(
            0,
            "/inject",
            json!({
                "username": user, "password": "e2e-pw", "recipients": recipients,
                "message": format!(
                    "From: News <news@{from}>\nTo: {to}\nSubject: inject\n\
                     X-Mail-Class: transactional\n\nhello\n"
                ),
            }),
        )
    };

    let mut reply = inject(domain, &[&to, suppressed]);
    for _ in 0..20 {
        // KumoMTA has just been restarted.
        if !matches!(&reply, Err(e) if e.to_string().contains("503")) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        reply = inject(domain, &[&to, suppressed]);
    }
    let reply = reply?;
    ensure!(reply["data"]["recipients"] == 1, "{reply}");
    ensure!(
        reply["data"]["rejected"][0]["address"] == suppressed,
        "the suppressed recipient is not named: {reply}"
    );

    let refused = inject("not-allowed.test", &[&to]);
    ensure!(
        matches!(&refused, Err(e) if e.to_string().contains("422")),
        "a From domain that is not allowed must be 422, got {refused:?}"
    );

    let message_id = to.clone();
    let message = wait(p, &ObserveQuery::Message { message_id })?;
    let Observation::Message { data } = message else {
        anyhow::bail!("unexpected observation {message:?}");
    };
    let header = super::dkim_signature_header(&data).context("not DKIM signed")?;
    let signature = crate::dkim::parse_dkim_signature(&header);
    ensure!(signature.domain() == Some(domain), "signed by {header}");

    let wire = wait(p, &ObserveQuery::Wire { message_id: to })?;
    let expected = "v-transactional.egress.test";
    ensure!(
        matches!(&wire, Observation::WireRecord { ehlo: Some(e), .. } if e == expected),
        "not sent by {expected}: {wire:?}"
    );
    Ok(())
}

/// Delivery takes a moment after acceptance.
fn wait(p: &dyn EnvironmentProvider, query: &ObserveQuery) -> anyhow::Result<Observation> {
    let mut last = p.observe(query);
    for _ in 0..30 {
        if last.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        last = p.observe(query);
    }
    last.context("the message did not arrive within 30 s")
}
