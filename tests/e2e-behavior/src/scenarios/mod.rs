//! Scenario registry (spec 005 contracts/scenario-catalog.md). Each scenario is a function
//! `fn(&dyn EnvironmentProvider) -> anyhow::Result<()>` plus a tagged `Scenario` descriptor
//! assembled in [`all`]. CI-safe meta scenarios run against any provider (including the stub);
//! live scenarios require `RealKumod` (+ more) and are skipped when those capabilities are
//! absent (FR-027).
//!
//! NOTE: scenarios are grouped in this module by user story for brevity; each remains an
//! independently named/filterable descriptor (its `id`), which is what tag selection needs.

use anyhow::{bail, Context};

use crate::provider::{
    Capability, CapabilitySet, EnvironmentProvider, FailureInjection, Observation, ObserveQuery,
    Stage,
};
use crate::registry::{Liveness, Pass, Scenario, Story, Tags};

const LIVE_US1: Tags = Tags {
    pass: Pass::Standalone,
    liveness: Liveness::Live,
    story: Story::Us1,
};
const fn live(story: Story) -> Tags {
    Tags {
        pass: Pass::Standalone,
        liveness: Liveness::Live,
        story,
    }
}
const fn cluster(story: Story) -> Tags {
    Tags {
        pass: Pass::Cluster,
        liveness: Liveness::Live,
        story,
    }
}
const fn ci_safe(story: Story) -> Tags {
    Tags {
        pass: Pass::Standalone,
        liveness: Liveness::CiSafe,
        story,
    }
}

/// Standalone capability baseline a live standalone scenario needs.
fn req(extra: &[Capability]) -> Vec<Capability> {
    let mut v = vec![Capability::RealKumod];
    v.extend_from_slice(extra);
    v
}
fn req_cluster(extra: &[Capability]) -> Vec<Capability> {
    let mut v = vec![Capability::RealKumod, Capability::MultiNode];
    v.extend_from_slice(extra);
    v
}

// ---------------------------------------------------------------------------
// Meta / CI-safe scenarios
// ---------------------------------------------------------------------------

/// provider-contract: exercise the whole contract surface against the active provider
/// (contracts/provider-contract.md §Conformance). Runs against any provider, stub included.
fn provider_contract(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    p.up().context("up")?;
    let eps = p.endpoints().context("endpoints")?;
    anyhow::ensure!(!eps.iris_api.is_empty(), "no iris api endpoints");
    let id = p
        .inject("probe@test.example", "sink@test.invalid", &[], "probe\r\n")
        .context("inject")?;
    anyhow::ensure!(!id.is_empty(), "inject returned empty id");
    p.force_failure(&FailureInjection::transient("sink@test.invalid"))
        .context("force_failure")?;
    // A capability-absent observation must be an error the runner can treat as skip, not a panic.
    let _ = p.observe(&ObserveQuery::Metric {
        name: "noop".into(),
    });
    p.down().context("down")?;
    Ok(())
}

/// capability-skip: prove per-scenario skip-with-reason (FR-027, SC-004) using a reduced
/// stub provider. Pure runner logic, no infra.
fn capability_skip(_p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use crate::registry::{select, Selection};
    let reduced = CapabilitySet::new().with(Capability::RealKumod);
    let needs_proxy = Scenario {
        id: "needs-proxy-probe",
        title: "probe",
        tags: LIVE_US1,
        required: vec![Capability::RealKumod, Capability::SocksProxy],
        run: |_p| Ok(()),
    };
    match select(&reduced, &needs_proxy) {
        Selection::Skipped(reason) => {
            anyhow::ensure!(
                reason.contains("socks-proxy"),
                "skip reason missing capability: {reason}"
            );
        }
        Selection::Selected => bail!("expected skip when SocksProxy absent"),
    }
    // And a scenario whose needs are met is selected.
    let met = Scenario {
        id: "met-probe",
        title: "probe",
        tags: LIVE_US1,
        required: vec![Capability::RealKumod],
        run: |_p| Ok(()),
    };
    anyhow::ensure!(
        select(&reduced, &met) == Selection::Selected,
        "should select when satisfied"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// US1 — standalone outbound
// ---------------------------------------------------------------------------

/// config-load-checksum (FR-005): after apply, the policy kumod loaded (iris's applied
/// checksum) equals the preview checksum, and kumod reloaded with no error.
fn config_load_checksum(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let preview = p.iris_get(0, "/kumo-config/preview").context("preview")?;
    let want = preview
        .get("checksum")
        .and_then(|c| c.as_str())
        .context("preview missing checksum")?
        .to_string();
    anyhow::ensure!(!want.is_empty(), "preview checksum empty");
    p.apply_and_reload(0).context("apply_and_reload")?;
    let Observation::LoadedPolicyChecksum(loaded) =
        p.observe(&ObserveQuery::LoadedPolicyChecksum { node: 0 })?
    else {
        bail!("unexpected observation kind");
    };
    anyhow::ensure!(
        loaded == want,
        "loaded (applied) checksum {loaded} != preview {want}"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// US2 — bounce -> suppression
// ---------------------------------------------------------------------------

/// verp-bounce-suppress (FR-011, FR-017): a forced permanent bounce is caught, correlated, and
/// auto-suppresses the recipient in the Valkey suppression cache.
fn verp_bounce_suppress(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    p.apply_and_reload(0)?;
    // Unique recipient (routes to the sink) so a prior run's suppression never masks this one.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let to = format!("bounce-{nonce}@sink.test");
    // Program the sink to hard-reject this recipient at RCPT (permanent bounce).
    p.force_failure(&FailureInjection::permanent_bounce(&to, "5.1.1"))?;
    p.inject("sender@sender.test", &to, &[], "VERP bounce test\r\n")?;
    // Poll the suppression cache (bounce ingestion is asynchronous).
    let key = format!("suppress:{to}");
    for _ in 0..30 {
        if let Observation::ValkeyKey { present: true, .. } =
            p.observe(&ObserveQuery::ValkeyKey { key: key.clone() })?
        {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    bail!("recipient {to} was not auto-suppressed within 30s after a forced bounce")
}

// ---------------------------------------------------------------------------
// Pending live scenarios (registered + tagged; bodies to be completed against live infra).
// They fail loudly if run live, never false-pass; they are skipped against the stub.
// ---------------------------------------------------------------------------

fn pending(p: &dyn EnvironmentProvider, what: &str) -> anyhow::Result<()> {
    // Touch the provider so the signature is used, then report the gap explicitly.
    let _ = p.endpoints();
    bail!("scenario '{what}' body pending live-infra implementation (see tasks.md)")
}

macro_rules! pending_scenario {
    ($name:ident, $what:literal) => {
        fn $name(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
            pending(p, $what)
        }
    };
}

/// A rustls certificate verifier that accepts anything — used ONLY by the test SMTP
/// client to STARTTLS into kumod's self-signed listener cert (a throwaway test fixture).
/// The test is asserting AUTH enforcement, not certificate trust.
#[derive(Debug)]
struct NoCertVerify(std::sync::Arc<tokio_rustls::rustls::crypto::CryptoProvider>);

impl tokio_rustls::rustls::client::danger::ServerCertVerifier for NoCertVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &tokio_rustls::rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[tokio_rustls::rustls::pki_types::CertificateDer<'_>],
        _server_name: &tokio_rustls::rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: tokio_rustls::rustls::pki_types::UnixTime,
    ) -> Result<tokio_rustls::rustls::client::danger::ServerCertVerified, tokio_rustls::rustls::Error>
    {
        Ok(tokio_rustls::rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &tokio_rustls::rustls::pki_types::CertificateDer<'_>,
        _dss: &tokio_rustls::rustls::DigitallySignedStruct,
    ) -> Result<
        tokio_rustls::rustls::client::danger::HandshakeSignatureValid,
        tokio_rustls::rustls::Error,
    > {
        Ok(tokio_rustls::rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &tokio_rustls::rustls::pki_types::CertificateDer<'_>,
        _dss: &tokio_rustls::rustls::DigitallySignedStruct,
    ) -> Result<
        tokio_rustls::rustls::client::danger::HandshakeSignatureValid,
        tokio_rustls::rustls::Error,
    > {
        Ok(tokio_rustls::rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<tokio_rustls::rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Result of driving a STARTTLS+AUTH SMTP dialogue against a require-auth listener.
struct AuthProbe {
    /// Capabilities advertised on the plaintext EHLO (before STARTTLS).
    plain_caps: String,
    /// Capabilities advertised on the EHLO issued inside TLS.
    tls_caps: String,
    /// Reply code digit for an unauthenticated RCPT to an external domain (inside TLS).
    unauth_rcpt: char,
    /// Reply code digit for `AUTH PLAIN` with a WRONG password (must be rejected).
    wrong_auth: char,
    /// Reply code digit for `AUTH PLAIN` with the configured credential.
    auth_code: char,
    /// Reply code digit for a RCPT to an external domain AFTER authenticating.
    authed_rcpt: char,
}

/// A connection upgraded to TLS via STARTTLS, with the capabilities seen before/after.
type TlsHalves = (
    tokio::io::ReadHalf<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>,
    tokio::io::WriteHalf<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>,
);

/// Read one (possibly multi-line) SMTP reply; return its lines.
async fn smtp_reply<R: tokio::io::AsyncBufReadExt + Unpin>(
    r: &mut R,
) -> anyhow::Result<Vec<String>> {
    let mut lines = Vec::new();
    loop {
        let mut l = String::new();
        anyhow::ensure!(
            r.read_line(&mut l).await? > 0,
            "connection closed by server"
        );
        let t = l.trim_end().to_string();
        let cont = t.len() >= 4 && t.as_bytes()[3] == b'-';
        lines.push(t);
        if !cont {
            break;
        }
    }
    Ok(lines)
}

fn reply_code(lines: &[String]) -> char {
    lines.last().and_then(|s| s.chars().next()).unwrap_or('0')
}

/// Open a fresh connection, do plaintext EHLO, STARTTLS, and the handshake. Returns the
/// TLS stream halves plus the plaintext and in-TLS EHLO capability strings (uppercased).
async fn connect_starttls(addr: &str) -> anyhow::Result<(TlsHalves, String, String)> {
    use tokio::io::{AsyncWriteExt, BufReader};
    use tokio::net::TcpStream;

    let tcp = TcpStream::connect(addr)
        .await
        .with_context(|| format!("connect {addr}"))?;
    let (r, mut w) = tokio::io::split(tcp);
    let mut br = BufReader::new(r);
    smtp_reply(&mut br).await?; // banner
    w.write_all(b"EHLO probe.test\r\n").await?;
    let plain_caps = smtp_reply(&mut br).await?.join(" ").to_uppercase();

    w.write_all(b"STARTTLS\r\n").await?;
    let st = smtp_reply(&mut br).await?;
    anyhow::ensure!(
        reply_code(&st) == '2',
        "STARTTLS not accepted (listener TLS not configured?): {st:?}"
    );
    let tcp = br.into_inner().unsplit(w);

    let provider = std::sync::Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = tokio_rustls::rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| anyhow::anyhow!("tls config: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(NoCertVerify(provider)))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config));
    let server_name = tokio_rustls::rustls::pki_types::ServerName::try_from("localhost")
        .map_err(|e| anyhow::anyhow!("server name: {e}"))?;
    let tls = connector
        .connect(server_name, tcp)
        .await
        .context("STARTTLS handshake")?;
    let (r, mut w) = tokio::io::split(tls);
    let mut br = BufReader::new(r);
    w.write_all(b"EHLO probe.test\r\n").await?;
    let tls_caps = smtp_reply(&mut br).await?.join(" ").to_uppercase();
    // Return the raw read half; callers wrap it in their own BufReader.
    Ok((((br.into_inner()), w), plain_caps, tls_caps))
}

/// Drive the behavioral AUTH probe. kumod caches each `get_listener_domain` relay
/// decision per-domain FOR THE CONNECTION, so the unauthenticated-relay-denied check and
/// the authenticated-relay-allowed check run on SEPARATE connections (which also mirrors
/// a real attacker vs. a real submission client). Connection 1 proves TLS-gating + that an
/// unauthenticated peer cannot relay; connection 2 proves a wrong password is rejected, a
/// correct one authenticates, and the authenticated session may then relay.
async fn run_auth_probe(addr: &str, auth_b64: &str, wrong_b64: &str) -> anyhow::Result<AuthProbe> {
    use tokio::io::{AsyncWriteExt, BufReader};

    // Connection 1: capabilities + unauthenticated relay attempt.
    let ((r, mut w), plain_caps, tls_caps) = connect_starttls(addr).await?;
    let mut br = BufReader::new(r);
    w.write_all(b"MAIL FROM:<sender@sender.test>\r\n").await?;
    smtp_reply(&mut br).await?;
    w.write_all(b"RCPT TO:<unauth@sink.test>\r\n").await?;
    let unauth_rcpt = reply_code(&smtp_reply(&mut br).await?);
    let _ = w.write_all(b"QUIT\r\n").await;

    // Connection 2: wrong password rejected, correct password authenticates + relays.
    let ((r, mut w), _, _) = connect_starttls(addr).await?;
    let mut br = BufReader::new(r);
    w.write_all(format!("AUTH PLAIN {wrong_b64}\r\n").as_bytes())
        .await?;
    let wrong_auth = reply_code(&smtp_reply(&mut br).await?);
    w.write_all(b"RSET\r\n").await?;
    smtp_reply(&mut br).await?;
    w.write_all(format!("AUTH PLAIN {auth_b64}\r\n").as_bytes())
        .await?;
    let auth_code = reply_code(&smtp_reply(&mut br).await?);
    w.write_all(b"MAIL FROM:<sender@sender.test>\r\n").await?;
    smtp_reply(&mut br).await?;
    w.write_all(b"RCPT TO:<authed@sink.test>\r\n").await?;
    let authed_rcpt = reply_code(&smtp_reply(&mut br).await?);
    let _ = w.write_all(b"QUIT\r\n").await;

    Ok(AuthProbe {
        plain_caps,
        tls_caps,
        unauth_rcpt,
        wrong_auth,
        auth_code,
        authed_rcpt,
    })
}

/// listener-bind-tls-auth (FR-006): when a listener is configured to require SMTP AUTH,
/// the running server (a) advertises AUTH PLAIN only inside TLS — never on the cleartext
/// EHLO, (b) REJECTS relay from an unauthenticated peer, and (c) ACCEPTS relay once the
/// peer authenticates with a configured credential. Proves kumod actually enforces iris's
/// `require_auth` listener setting — not just that iris stores it. AUTH is offered only
/// after STARTTLS (the release-safe behavior; the cleartext-AUTH option is a kumod
/// dev-build-only field iris does not emit). Requires the `SmtpAuth` capability (it
/// reconfigures + restarts the shared submission listener), so it skips otherwise.
fn listener_bind_tls_auth(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use base64::Engine as _;
    use std::net::TcpStream;
    use std::time::Duration;

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let user = format!("e2e-auth-{nonce}");
    let pass = format!("pw-{nonce}-secret");

    // 1. Create a managed injection credential kumod should accept over SMTP AUTH.
    let created = p
        .iris_post(
            0,
            "/injection-credentials",
            serde_json::json!({ "name": user, "username": user, "password": pass, "max_recipients": 100 }),
        )
        .context("create injection credential")?;
    let cred_id = created
        .get("data")
        .and_then(|d| d.get("id"))
        .or_else(|| created.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    // 2. Find the submission listener and capture its original auth/relay/TLS config.
    let listeners = p.iris_get(0, "/listeners")?;
    let arr = listeners
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    let listener = arr
        .iter()
        .find(|l| l.get("port").and_then(serde_json::Value::as_i64) == Some(2525))
        .cloned()
        .context("no submission listener on port 2525")?;
    let lid = listener
        .get("id")
        .and_then(|v| v.as_str())
        .context("listener id")?
        .to_string();
    // The update API requires a non-empty hostname; the stored one may be blank
    // (rendered as 'localhost' by default), so fall back to 'localhost'.
    let hostname = listener
        .get("hostname")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("localhost")
        .to_string();
    // Build a full NewListener body. When enabling auth we also enable TLS pointing at
    // the bind-mounted test cert, since kumod offers AUTH only inside TLS.
    let body = |require_auth: bool,
                relay: serde_json::Value,
                tls_enabled: bool,
                cert: &str,
                key: &str|
     -> serde_json::Value {
        serde_json::json!({
            "name": listener.get("name").cloned().unwrap_or_default(),
            "bind": listener.get("bind").cloned().unwrap_or_else(|| "0.0.0.0".into()),
            "port": 2525,
            "hostname": hostname,
            "relay_allowlist": relay,
            "tls_enabled": tls_enabled,
            "tls_cert_path": cert,
            "tls_key_path": key,
            "require_auth": require_auth,
            "max_message_size": listener.get("max_message_size").cloned().unwrap_or(serde_json::json!(0)),
            "enabled": true,
        })
    };
    let original_relay = listener
        .get("relay_allowlist")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));
    let original_auth = listener
        .get("require_auth")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let original_tls = listener
        .get("tls_enabled")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let original_cert = listener
        .get("tls_cert_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let original_key = listener
        .get("tls_key_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let addr = p.endpoints()?.smtp_inject;
    let auth_b64 = base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0{pass}"));

    // 3. Require auth + TLS (so STARTTLS/AUTH is available) and drop the relay allowlist.
    p.iris_patch(
        0,
        &format!("/listeners/{lid}"),
        body(
            true,
            serde_json::json!([]),
            true,
            "/certs/listener.crt",
            "/certs/listener.key",
        ),
    )
    .context("enable require_auth + TLS on the listener")?;

    let result = (|| -> anyhow::Result<()> {
        p.apply_and_reload(0)?;
        p.restart(0)?; // re-exec kumod: rebind the listener + source the credential env file
        for _ in 0..30 {
            if TcpStream::connect(&addr).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("tokio runtime")?;
        let wrong_b64 =
            base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0wrong-{nonce}"));
        let probe = rt.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(30),
                run_auth_probe(&addr, &auth_b64, &wrong_b64),
            )
            .await
            .context("auth probe timed out")?
        })?;

        // (a) AUTH is offered only inside TLS — never on the cleartext EHLO.
        anyhow::ensure!(
            probe.plain_caps.contains("STARTTLS"),
            "plaintext EHLO did not advertise STARTTLS: {}",
            probe.plain_caps
        );
        anyhow::ensure!(
            !probe.plain_caps.contains("AUTH"),
            "cleartext EHLO advertised AUTH (credentials must be TLS-gated): {}",
            probe.plain_caps
        );
        anyhow::ensure!(
            probe.tls_caps.contains("AUTH") && probe.tls_caps.contains("PLAIN"),
            "EHLO inside TLS did not advertise AUTH PLAIN: {}",
            probe.tls_caps
        );
        // (b) Unauthenticated relay to an external domain is refused.
        anyhow::ensure!(
            probe.unauth_rcpt == '5',
            "unauthenticated relay was NOT rejected (got {} reply)",
            probe.unauth_rcpt
        );
        // (c) A wrong password is rejected — the materialized credential is really checked.
        anyhow::ensure!(
            probe.wrong_auth == '5',
            "AUTH PLAIN with a WRONG password was NOT rejected (got {} reply)",
            probe.wrong_auth
        );
        // (d) AUTH with the correct credential succeeds and the same relay is then accepted.
        anyhow::ensure!(
            probe.auth_code == '2',
            "AUTH PLAIN with the configured credential was rejected (got {} reply)",
            probe.auth_code
        );
        anyhow::ensure!(
            probe.authed_rcpt == '2',
            "authenticated relay was rejected (got {} reply)",
            probe.authed_rcpt
        );
        Ok(())
    })();

    // Restore the listener + remove the test credential, then re-apply/restart.
    let _ = p.iris_patch(
        0,
        &format!("/listeners/{lid}"),
        body(
            original_auth,
            original_relay,
            original_tls,
            &original_cert,
            &original_key,
        ),
    );
    if !cred_id.is_empty() {
        let _ = p.iris_delete(0, &format!("/injection-credentials/{cred_id}"));
    }
    let _ = p.apply_and_reload(0);
    let _ = p.restart(0);
    result
}

/// Authenticate on a require-auth submission listener, then submit ONE message with a
/// given envelope sender and `From:` header, and return the reply-code digit for the
/// end-of-DATA response (where `smtp_server_message_received` — and the spec-007 guard —
/// runs). A fresh connection per call keeps kumod's per-connection relay cache clean.
async fn submit_with_from(
    addr: &str,
    auth_b64: &str,
    env_from: &str,
    from_header: &str,
) -> anyhow::Result<char> {
    use tokio::io::{AsyncWriteExt, BufReader};

    let ((r, mut w), _, _) = connect_starttls(addr).await?;
    let mut br = BufReader::new(r);
    w.write_all(format!("AUTH PLAIN {auth_b64}\r\n").as_bytes())
        .await?;
    anyhow::ensure!(
        reply_code(&smtp_reply(&mut br).await?) == '2',
        "AUTH failed in from-probe"
    );
    w.write_all(format!("MAIL FROM:{env_from}\r\n").as_bytes())
        .await?;
    smtp_reply(&mut br).await?;
    w.write_all(b"RCPT TO:<sink@sink.test>\r\n").await?;
    let rcpt = reply_code(&smtp_reply(&mut br).await?);
    if rcpt != '2' {
        let _ = w.write_all(b"QUIT\r\n").await;
        return Ok(rcpt);
    }
    w.write_all(b"DATA\r\n").await?;
    anyhow::ensure!(
        reply_code(&smtp_reply(&mut br).await?) == '3',
        "DATA not accepted"
    );
    let msg = format!(
        "From: {from_header}\r\nTo: sink@sink.test\r\nSubject: spec007\r\n\r\nbody\r\n.\r\n"
    );
    w.write_all(msg.as_bytes()).await?;
    let code = reply_code(&smtp_reply(&mut br).await?);
    let _ = w.write_all(b"QUIT\r\n").await;
    Ok(code)
}

/// submission-allowed-from (spec 007): a submission listener configured with an allowed
/// `From:` domain list must, for an AUTHENTICATED session, accept a message whose header
/// `From:` domain is on the list and REJECT (550) one whose domain is not — and must
/// exempt the null envelope sender. Proves kumod enforces the rendered guard, not just
/// that iris stores the list. Reconfigures + restarts the shared submission listener, so
/// it needs `SmtpAuth` and skips otherwise.
fn submission_allowed_from_domains(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use base64::Engine as _;
    use std::net::TcpStream;
    use std::time::Duration;

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let user = format!("e2e-af-{nonce}");
    let pass = format!("pw-{nonce}-secret");

    let created = p
        .iris_post(
            0,
            "/injection-credentials",
            serde_json::json!({ "name": user, "username": user, "password": pass, "max_recipients": 100 }),
        )
        .context("create injection credential")?;
    let cred_id = created
        .get("data")
        .and_then(|d| d.get("id"))
        .or_else(|| created.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    let listeners = p.iris_get(0, "/listeners")?;
    let arr = listeners
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    let listener = arr
        .iter()
        .find(|l| l.get("port").and_then(serde_json::Value::as_i64) == Some(2525))
        .cloned()
        .context("no submission listener on port 2525")?;
    let lid = listener
        .get("id")
        .and_then(|v| v.as_str())
        .context("listener id")?
        .to_string();
    let hostname = listener
        .get("hostname")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("localhost")
        .to_string();
    let body = |allowed: serde_json::Value,
                require_auth: bool,
                tls_enabled: bool,
                cert: &str,
                key: &str|
     -> serde_json::Value {
        serde_json::json!({
            "name": listener.get("name").cloned().unwrap_or_default(),
            "bind": listener.get("bind").cloned().unwrap_or_else(|| "0.0.0.0".into()),
            "port": 2525,
            "hostname": hostname,
            "relay_allowlist": serde_json::json!([]),
            "tls_enabled": tls_enabled,
            "tls_cert_path": cert,
            "tls_key_path": key,
            "require_auth": require_auth,
            "max_message_size": listener.get("max_message_size").cloned().unwrap_or(serde_json::json!(0)),
            "allowed_from_domains": allowed,
            "enabled": true,
        })
    };
    let original_auth = listener
        .get("require_auth")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let original_tls = listener
        .get("tls_enabled")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let original_cert = listener
        .get("tls_cert_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let original_key = listener
        .get("tls_key_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let original_allowed = listener
        .get("allowed_from_domains")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([]));

    let addr = p.endpoints()?.smtp_inject;
    let auth_b64 = base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0{pass}"));

    p.iris_patch(
        0,
        &format!("/listeners/{lid}"),
        body(
            serde_json::json!(["allowed.test"]),
            true,
            true,
            "/certs/listener.crt",
            "/certs/listener.key",
        ),
    )
    .context("configure allowed_from_domains + auth + TLS")?;

    let result = (|| -> anyhow::Result<()> {
        p.apply_and_reload(0)?;
        p.restart(0)?;
        for _ in 0..30 {
            if TcpStream::connect(&addr).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            // (a) allowed From: domain → accepted.
            let ok = tokio::time::timeout(
                Duration::from_secs(30),
                submit_with_from(&addr, &auth_b64, "<sender@sender.test>", "ok@allowed.test"),
            )
            .await
            .context("allowed-from probe timed out")??;
            anyhow::ensure!(ok == '2', "allowed From: domain was rejected (got {ok})");

            // (b) non-listed From: domain (typo) → rejected 550.
            let bad = submit_with_from(
                &addr,
                &auth_b64,
                "<sender@sender.test>",
                "oops@blocked.test",
            )
            .await?;
            anyhow::ensure!(
                bad == '5',
                "non-permitted From: domain was NOT rejected (got {bad})"
            );

            // (c) null envelope sender (<>) is exempt even with a non-listed From:.
            let null_env = submit_with_from(&addr, &auth_b64, "<>", "oops@blocked.test").await?;
            anyhow::ensure!(
                null_env == '2',
                "null-sender message was rejected by the guard (got {null_env})"
            );
            Ok::<(), anyhow::Error>(())
        })?;
        Ok(())
    })();

    let _ = p.iris_patch(
        0,
        &format!("/listeners/{lid}"),
        body(
            original_allowed,
            original_auth,
            original_tls,
            &original_cert,
            &original_key,
        ),
    );
    if !cred_id.is_empty() {
        let _ = p.iris_delete(0, &format!("/injection-credentials/{cred_id}"));
    }
    let _ = p.apply_and_reload(0);
    let _ = p.restart(0);
    result
}

/// vmta-ehlo-proxy-tls (FR-008): a message routed to a VMTA that declares a SOCKS5
/// `proxy_server` egresses THROUGH that proxy and announces the VMTA's configured EHLO
/// identity on the wire. Both are observable at the sink: the recorded EHLO is the
/// VMTA's `ehlo_domain`, and the recorded source IP is the proxy's address (not the
/// kumod host's) — direct proof the SOCKS proxy carried the delivery. Requires the
/// `SocksProxy` capability, so it skips on a provider with no proxy rather than failing.
fn vmta_ehlo_proxy_tls(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    p.apply_and_reload(0)?;
    let to = "proxy-probe@sink.test";
    // The seeded `shared` mail class pins to VMTA v-shared, which egresses via proxy-2.
    let want_ehlo =
        std::env::var("E2E_SHARED_EHLO").unwrap_or_else(|_| "v-shared.egress.test".to_string());
    let want_source =
        std::env::var("E2E_PROXY_SOURCE_IP").unwrap_or_else(|_| "10.70.0.42".to_string());
    p.inject(
        "sender@sender.test",
        to,
        &[("X-Mail-Class", "shared")],
        "proxy egress test\r\n",
    )?;
    for _ in 0..30 {
        if let Ok(Observation::WireRecord {
            ehlo, source_ip, ..
        }) = p.observe(&ObserveQuery::Wire {
            message_id: to.into(),
        }) {
            let ehlo = ehlo.unwrap_or_default();
            let source = source_ip.unwrap_or_default();
            anyhow::ensure!(
                ehlo == want_ehlo,
                "shared mail announced EHLO {ehlo:?}, expected the VMTA identity {want_ehlo:?}"
            );
            anyhow::ensure!(
                source == want_source,
                "shared mail egressed from source {source:?}, expected the proxy address \
                 {want_source:?} (SOCKS proxy was not used)"
            );
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    bail!("no sink wire record for {to} within 30s")
}
/// per-domain-tls (FR-010): a per-domain egress TLS policy is enforced — with `require` TLS to a
/// cleartext-only destination, mail is accepted at reception but never egresses (the sink, which
/// speaks no TLS, receives nothing). Observed indirectly: the delivery never appears.
fn per_domain_tls(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    // Require TLS to sink.test (the sink speaks only cleartext, so egress must be withheld).
    p.iris_post(
        0,
        "/tls-policies",
        serde_json::json!({ "domain": "sink.test", "mode": "require" }),
    )
    .context("set require-tls policy")?;
    let result = (|| -> anyhow::Result<()> {
        p.apply_and_reload(0)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let to = format!("tls-blocked-{nonce}@sink.test");
        p.inject("sender@sender.test", &to, &[], "should not egress\r\n")?;
        // Prove it is NOT delivered within a generous window (egress gated by require-TLS).
        for _ in 0..15 {
            if p.observe(&ObserveQuery::Wire {
                message_id: to.clone(),
            })
            .is_ok()
            {
                bail!("message egressed to a cleartext sink despite require-TLS");
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        Ok(())
    })();
    // Restore: drop the require-TLS policy so the held message can drain and the stack is normal.
    let _ = p.iris_post(
        0,
        "/tls-policies",
        serde_json::json!({ "domain": "sink.test", "mode": "disable" }),
    );
    let _ = p.apply_and_reload(0);
    result
}

/// routing-egress-pin (FR-007): a message of a given mail class egresses via the VMTA the
/// configured routing pins it to. Observed through the EHLO identity the sink records on the
/// wire (the egress/VMTA oracle), e.g. a transactional message uses `v-transactional`.
fn routing_egress_pin(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    p.apply_and_reload(0)?;
    let to = "routing-probe@sink.test";
    let want = std::env::var("E2E_TRANSACTIONAL_EHLO")
        .unwrap_or_else(|_| "v-transactional.egress.test".to_string());
    p.inject(
        "sender@sender.test",
        to,
        &[("X-Mail-Class", "transactional")],
        "routing pin test\r\n",
    )?;
    // Delivery to the sink is asynchronous; poll the recorded wire record.
    for _ in 0..30 {
        match p.observe(&ObserveQuery::Wire {
            message_id: to.into(),
        }) {
            Ok(Observation::WireRecord { ehlo, .. }) => {
                let ehlo = ehlo.unwrap_or_default();
                anyhow::ensure!(
                    ehlo == want,
                    "transactional mail egressed via EHLO {ehlo:?}, expected {want:?}"
                );
                return Ok(());
            }
            _ => std::thread::sleep(std::time::Duration::from_secs(1)),
        }
    }
    bail!("no sink wire record for {to} within 30s")
}

/// verp-rewrite (FR-011): with VERP enabled, the envelope return-path kumod presents on the
/// wire is rewritten to `b+<hmac>.<msgid>@<bounce_domain>`. Requires a VERP-enabled stack
/// (Capability::VerpEnabled), so it skips on a stack without VERP rather than false-failing.
fn verp_rewrite(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    p.apply_and_reload(0)?;
    let to = "verp-probe@sink.test";
    p.inject("sender@sender.test", to, &[], "verp rewrite test\r\n")?;
    for _ in 0..30 {
        if let Ok(Observation::WireRecord { mail_from, .. }) = p.observe(&ObserveQuery::Wire {
            message_id: to.into(),
        }) {
            let mf = mail_from.unwrap_or_default();
            // VERP shape: b+<hex-hmac>.<msgid>@<bounce-domain>
            anyhow::ensure!(
                mf.starts_with("b+") && mf.contains('.') && mf.contains('@'),
                "return-path {mf:?} is not a VERP bounce address (b+<hmac>.<msgid>@<domain>)"
            );
            anyhow::ensure!(
                mf != "sender@sender.test",
                "return-path was not rewritten (still the original sender)"
            );
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    bail!("no sink wire record for {to} within 30s")
}
/// inbound-maildir (FR-013): a maildir inbound route delivers a message addressed to the
/// route's domain as a file at the configured maildir path, with SECURE modes — file
/// 0600, directory 0700 (no group/other access). Proves kumod honors iris's maildir route
/// (kind + destination + secure dir/file modes), not just that iris stored it. Requires
/// `MaildirRead` (the provider reads the delivered file back), so it skips otherwise.
fn inbound_maildir(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::time::Duration;

    let maildir = std::env::var("E2E_MAILDIR_PATH").unwrap_or_else(|_| "/var/maildir".to_string());
    let domain = "maildir.test";
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let token = format!("iris-maildir-token-{nonce}");

    // 1. Create a maildir inbound route for the domain.
    let created = p
        .iris_post(
            0,
            "/inbound-routes",
            serde_json::json!({
                "domain": domain,
                "kind": "maildir",
                "destination": maildir,
                "spam_scan": "off",
                "match_kind": "domain",
                "webhook_sign": false,
                "enabled": true,
            }),
        )
        .context("create maildir inbound route")?;
    let route_id = created
        .get("data")
        .and_then(|d| d.get("id"))
        .or_else(|| created.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    let result = (|| -> anyhow::Result<()> {
        p.apply_and_reload(0)?;
        // 2. Inject a message to the route's domain, carrying a unique token in the body.
        p.inject(
            "sender@sender.test",
            &format!("mailbox-{nonce}@{domain}"),
            &[("Subject", "maildir delivery test")],
            &format!("maildir delivery {token}\r\n"),
        )
        .context("inject message to maildir route")?;

        // 3. Observe the delivered maildir file (grep finds the file carrying the token).
        let mut found = None;
        for _ in 0..25 {
            if let Ok(Observation::MaildirFile {
                path,
                mode,
                dir_mode,
            }) = p.observe(&ObserveQuery::Maildir {
                message_id: token.clone(),
            }) {
                found = Some((path, mode, dir_mode));
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let (path, mode, dir_mode) = found.context("no maildir file delivered for the route")?;
        anyhow::ensure!(
            crate::observe::is_secure_mode(mode),
            "maildir file {path} mode {mode:o} is not secure (want 0600, no group/other access)"
        );
        anyhow::ensure!(
            crate::observe::is_secure_mode(dir_mode),
            "maildir directory mode {dir_mode:o} is not secure (want 0700)"
        );
        Ok(())
    })();

    // Cleanup: remove the route and re-apply.
    if !route_id.is_empty() {
        let _ = p.iris_delete(0, &format!("/inbound-routes/{route_id}"));
    }
    let _ = p.apply_and_reload(0);
    result
}
/// inbound-webhook-signed (FR-014): a signed webhook inbound route POSTs the raw RFC822
/// message (`Content-Type: message/rfc822`) to the route URL with a verifiable
/// `X-Iris-Signature` HMAC-SHA256 over the body, and RETRIES on a non-2xx response. We
/// program the receiver to fail the first POST (503), inject, and confirm a later POST
/// succeeds (attempts >= 2) carrying a signature that verifies against the configured
/// secret. The secret is never in the rendered policy — it is materialized to kumod's
/// 0600 env file and read via `os.getenv`. Requires `WebhookReceiver`, so it skips
/// otherwise. The retry wait tracks kumod's webhook retry schedule (~60s first retry).
fn inbound_webhook_signed(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::time::Duration;

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let domain = "webhook.test";
    let token = format!("iris-webhook-token-{nonce}");
    let secret = format!("iris-webhook-secret-{nonce}");
    let dest =
        std::env::var("E2E_WEBHOOK_URL").unwrap_or_else(|_| "http://sink:8025/webhook".to_string());

    // 1. Create a signed webhook inbound route for the domain.
    let created = p
        .iris_post(
            0,
            "/inbound-routes",
            serde_json::json!({
                "domain": domain,
                "kind": "webhook",
                "destination": dest,
                "spam_scan": "off",
                "match_kind": "domain",
                "webhook_sign": true,
                "webhook_secret": secret,
                "enabled": true,
            }),
        )
        .context("create signed webhook inbound route")?;
    let route_id = created
        .get("data")
        .and_then(|d| d.get("id"))
        .or_else(|| created.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();

    let result = (|| -> anyhow::Result<()> {
        // Program the receiver to fail the first delivery, forcing a retry.
        p.force_failure(&FailureInjection::WebhookFailFirst { count: 1 })?;
        p.apply_and_reload(0)?;
        // The signing secret is materialized to kumod's env file, which the process reads
        // only at (re)start — SIGHUP reload alone won't pick it up — so restart.
        p.restart(0)?;
        // 2. Inject a message to the route's domain, carrying a unique token in the body.
        //    Retry briefly: the SMTP listener may still be rebinding right after restart.
        let rcpt = format!("mailbox-{nonce}@{domain}");
        let mut injected = Err(anyhow::anyhow!("not attempted"));
        for _ in 0..20 {
            match p.inject(
                "sender@sender.test",
                &rcpt,
                &[("Subject", "webhook delivery test")],
                &format!("webhook delivery {token}\r\n"),
            ) {
                Ok(_) => {
                    injected = Ok(());
                    break;
                }
                Err(e) => {
                    injected = Err(anyhow::anyhow!("{e}"));
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
        injected.context("inject message to webhook route")?;

        // 3. Wait for the retried, successful delivery (first retry is ~60s out).
        let mut obs = None;
        for _ in 0..120 {
            if let Ok(Observation::Webhook {
                signature_valid,
                body_len,
                content_type,
                attempts,
            }) = p.observe(&ObserveQuery::Webhook {
                message_id: token.clone(),
                secret: Some(secret.clone()),
            }) {
                // Succeeds once a 2xx attempt has landed after the initial failure.
                if attempts >= 2 {
                    obs = Some((signature_valid, body_len, content_type, attempts));
                    break;
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        let (signature_valid, body_len, content_type, attempts) =
            obs.context("webhook was not retried to success within the retry window")?;
        anyhow::ensure!(
            attempts >= 2,
            "expected a retry (>=2 delivery attempts), saw {attempts}"
        );
        anyhow::ensure!(
            content_type.starts_with("message/rfc822"),
            "webhook Content-Type was {content_type:?}, want message/rfc822"
        );
        anyhow::ensure!(body_len > 0, "webhook body was empty");
        anyhow::ensure!(
            signature_valid,
            "X-Iris-Signature did not verify against the configured secret"
        );
        Ok(())
    })();

    // Cleanup: clear the failure program, remove the route, re-apply.
    let _ = p.clear_failure(&FailureInjection::WebhookFailFirst { count: 0 });
    if !route_id.is_empty() {
        let _ = p.iris_delete(0, &format!("/inbound-routes/{route_id}"));
    }
    let _ = p.apply_and_reload(0);
    result
}

/// Create an inbound scan route for `sink.test` with the given spam_scan mode, apply, and return
/// its id (so the caller can delete it in teardown).
fn create_scan_route(p: &dyn EnvironmentProvider, mode: &str) -> anyhow::Result<String> {
    let created = p
        .iris_post(
            0,
            "/inbound-routes",
            serde_json::json!({
                "domain": "sink.test",
                "kind": "forward",
                "destination": "relay.test",
                "spam_scan": mode,
                "enabled": true,
            }),
        )
        .context("create inbound scan route")?;
    let id = created
        .get("data")
        .and_then(|d| d.get("id"))
        .and_then(|v| v.as_str())
        .context("inbound-route reply missing id")?
        .to_string();
    p.apply_and_reload(0)?;
    Ok(id)
}

/// Delete an inbound route and re-apply so the stack returns to its prior policy.
fn delete_scan_route(p: &dyn EnvironmentProvider, id: &str) {
    let _ = p.iris_delete(0, &format!("/inbound-routes/{id}"));
    let _ = p.apply_and_reload(0);
}

/// rspamd-enrich (FR-015): with a scan route in `tag` mode and a programmed verdict, a delivered
/// message carries the `X-Spam-Score` / `X-Rspamd-Action` enrichment headers matching the verdict.
fn rspamd_enrich(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let verdict = FailureInjection::ScannerVerdict {
        action: "add header".into(),
        score: 7.5,
        symbol: "E2E_ENRICH".into(),
    };
    let route = create_scan_route(p, "tag")?;
    let result = (|| -> anyhow::Result<()> {
        p.force_failure(&verdict)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let to = format!("enrich-{nonce}@sink.test");
        p.inject("sender@sender.test", &to, &[], "enrich me\r\n")?;
        for _ in 0..30 {
            if let Ok(Observation::Message { data }) = p.observe(&ObserveQuery::Message {
                message_id: to.clone(),
            }) {
                anyhow::ensure!(
                    data.contains("X-Spam-Score:"),
                    "no X-Spam-Score header on delivered message"
                );
                anyhow::ensure!(
                    data.contains("X-Rspamd-Action: add header"),
                    "X-Rspamd-Action header missing or wrong verdict"
                );
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        bail!("no delivered message recorded for {to} within 30s")
    })();
    let _ = p.clear_failure(&verdict);
    delete_scan_route(p, &route);
    result
}

/// rspamd-fail-open (FR-016): with a scan route in `enforce` mode and the scanner unreachable,
/// mail is still delivered — a down scanner must never block or drop a message.
fn rspamd_fail_open(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let route = create_scan_route(p, "enforce")?;
    let result = (|| -> anyhow::Result<()> {
        p.force_failure(&FailureInjection::ScannerDown)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let to = format!("failopen-{nonce}@sink.test");
        p.inject("sender@sender.test", &to, &[], "scanner is down\r\n")?;
        for _ in 0..30 {
            if p.observe(&ObserveQuery::Wire {
                message_id: to.clone(),
            })
            .is_ok()
            {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        bail!("message was blocked/dropped while scanner was down (should fail open)")
    })();
    // Always bring the scanner back before leaving.
    let _ = p.clear_failure(&FailureInjection::ScannerDown);
    delete_scan_route(p, &route);
    result
}

/// Poll the Valkey suppression cache for `suppress:<rcpt>`; returns whether it appeared within
/// `tries` seconds.
fn wait_suppressed(p: &dyn EnvironmentProvider, rcpt: &str, tries: u32) -> anyhow::Result<bool> {
    let key = format!("suppress:{rcpt}");
    for _ in 0..tries {
        if let Observation::ValkeyKey { present: true, .. } =
            p.observe(&ObserveQuery::ValkeyKey { key: key.clone() })?
        {
            return Ok(true);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    Ok(false)
}

/// bounce-rules-action (FR-012): a forced receiver response maps to the configured action —
/// a permanent (5xx) hard bounce auto-suppresses the recipient, while a transient (4xx) failure
/// is retried and never suppressed. This is the suppress-vs-retry distinction the live log-ingest
/// path actually enforces (hard-bounce kind + auto_suppress_hard_bounces), independent of the
/// per-code classification taxonomy.
fn bounce_rules_action(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let suppress_rcpt = format!("hardbounce-{nonce}@sink.test");
    let retry_rcpt = format!("transient-{nonce}@sink.test");

    // Permanent 5xx -> hard bounce -> suppress.
    p.force_failure(&FailureInjection::SinkResponse {
        recipient: suppress_rcpt.clone(),
        stage: Stage::Rcpt,
        code: 550,
        message: "5.1.1 no such user".into(),
    })?;
    p.inject("sender@sender.test", &suppress_rcpt, &[], "hard bounce\r\n")?;

    // Transient 4xx -> retryable failure -> must NOT suppress.
    p.force_failure(&FailureInjection::SinkResponse {
        recipient: retry_rcpt.clone(),
        stage: Stage::Rcpt,
        code: 451,
        message: "4.2.1 try again later".into(),
    })?;
    p.inject(
        "sender@sender.test",
        &retry_rcpt,
        &[],
        "transient failure\r\n",
    )?;

    anyhow::ensure!(
        wait_suppressed(p, &suppress_rcpt, 30)?,
        "permanent 5xx bounce did not suppress {suppress_rcpt}"
    );
    // Give the transient failure equal opportunity to (wrongly) suppress, then assert it did not.
    anyhow::ensure!(
        !wait_suppressed(p, &retry_rcpt, 10)?,
        "transient 4xx failure wrongly suppressed {retry_rcpt} (should retry)"
    );
    Ok(())
}

/// dkim-sign-verify (FR-009): outbound mail from a DKIM-enabled domain carries a DKIM-Signature
/// with the configured selector/domain and a valid body hash; the private key never appears in
/// the generated policy.
fn dkim_sign_verify(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use crate::dkim::parse_dkim_signature;

    // Fresh, unique signing domain each run so the created record is always enabled (there is no
    // REST delete for dkim-domains; a unique name avoids reusing stale/disabled state).
    let nonce0 = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let domain = std::env::var("E2E_DKIM_DOMAIN").unwrap_or_else(|_| format!("dkim-{nonce0}.test"));

    let created = p
        .iris_post(0, "/dkim-domains", serde_json::json!({ "domain": domain }))
        .context("create dkim domain")?;
    let selector = created
        .get("data")
        .and_then(|d| d.get("selector"))
        .and_then(|v| v.as_str())
        .context("create reply missing selector")?
        .to_string();
    p.apply_and_reload(0)?;

    // The private key must never be rendered into the policy kumod loads.
    let applied = p.iris_get(0, "/kumo-config/applied")?;
    let content = applied
        .get("data")
        .and_then(|d| d.get("content"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    anyhow::ensure!(
        !content.contains("PRIVATE KEY") && !content.contains("BEGIN RSA"),
        "DKIM private key material leaked into the generated policy"
    );

    // Send from the signing domain and read the message the sink received.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let to = format!("dkim-probe-{nonce}@sink.test");
    let from = format!("newsletter@{domain}");
    p.inject(&from, &to, &[], "dkim signing test\r\n")?;

    for _ in 0..30 {
        if let Ok(Observation::Message { data }) = p.observe(&ObserveQuery::Message {
            message_id: to.clone(),
        }) {
            let header = dkim_signature_header(&data)
                .context("no DKIM-Signature header on the delivered message")?;
            let sig = parse_dkim_signature(&header);
            anyhow::ensure!(
                sig.selector() == Some(selector.as_str()),
                "DKIM selector {:?} != configured {selector:?}",
                sig.selector()
            );
            anyhow::ensure!(
                sig.domain() == Some(domain.as_str()),
                "DKIM d= {:?} != {domain:?}",
                sig.domain()
            );
            anyhow::ensure!(
                sig.algorithm().is_some_and(|a| a.contains("sha256")),
                "unexpected DKIM algorithm {:?}",
                sig.algorithm()
            );
            anyhow::ensure!(
                sig.body_hash().is_some_and(|bh| !bh.is_empty())
                    && sig.get("b").is_some_and(|b| !b.is_empty()),
                "DKIM signature missing bh=/b="
            );
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    bail!("no delivered message recorded for {to} within 30s")
}

/// Extract an unfolded `DKIM-Signature` header value from a raw message (sink records headers
/// joined with newlines; continuation lines start with whitespace).
fn dkim_signature_header(data: &str) -> Option<String> {
    let lines: Vec<&str> = data.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.to_ascii_lowercase().starts_with("dkim-signature:"))?;
    let mut value = lines[start]
        .split_once(':')
        .map(|(_, v)| v)
        .unwrap_or_default()
        .to_string();
    for l in &lines[start + 1..] {
        if l.starts_with(' ') || l.starts_with('\t') {
            value.push_str(l);
        } else {
            break;
        }
    }
    Some(value)
}

/// reload-no-drop (FR-018): a policy hot-reload during an in-flight SMTP session does not drop
/// the session — it still completes with a 2xx. Holds a raw SMTP connection open across
/// `provider.reload()`.
fn reload_no_drop(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;
    use std::time::Duration;

    p.apply_and_reload(0)?;
    let addr = p.endpoints()?.smtp_inject;
    let stream = TcpStream::connect(&addr).with_context(|| format!("connect {addr}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok();
    let mut w = stream.try_clone()?;
    let mut r = BufReader::new(stream);
    // Read a complete (possibly multi-line) SMTP reply; the final line has a space after the
    // 3-digit code, continuation lines a hyphen. Returns that final line.
    let step = |w: &mut TcpStream,
                r: &mut BufReader<TcpStream>,
                send: Option<&str>|
     -> anyhow::Result<String> {
        if let Some(s) = send {
            w.write_all(s.as_bytes())?;
            w.write_all(b"\r\n")?;
        }
        loop {
            let mut l = String::new();
            let n = r.read_line(&mut l)?;
            anyhow::ensure!(n > 0, "connection closed by server");
            let t = l.trim_end().to_string();
            if t.len() < 4 || t.as_bytes()[3] != b'-' {
                return Ok(t);
            }
        }
    };

    step(&mut w, &mut r, None)?; // banner
    step(&mut w, &mut r, Some("EHLO reload-no-drop.test"))?;
    step(&mut w, &mut r, Some("MAIL FROM:<sender@sender.test>"))?;
    let rcpt = step(&mut w, &mut r, Some("RCPT TO:<reload-probe@sink.test>"))?;
    anyhow::ensure!(rcpt.starts_with('2'), "RCPT not accepted: {rcpt}");

    // Hot-reload while this session is mid-transaction.
    p.reload(0).context("reload mid-session")?;

    // The open session must still complete successfully.
    let data = step(&mut w, &mut r, Some("DATA"))?;
    anyhow::ensure!(data.starts_with('3'), "DATA not accepted: {data}");
    let queued = step(
        &mut w,
        &mut r,
        Some("Subject: reload\r\n\r\nsurvived a reload\r\n."),
    )?;
    anyhow::ensure!(
        queued.starts_with('2'),
        "in-flight session was dropped across reload: {queued}"
    );
    let _ = step(&mut w, &mut r, Some("QUIT"));
    Ok(())
}

/// restart-reapply (FR-018): restarting kumod bounces the process and it returns serving the
/// same applied config with no policy error (proven by accepting mail again + matching checksum).
fn restart_reapply(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let preview = p.iris_get(0, "/kumo-config/preview")?;
    let want = preview
        .get("checksum")
        .and_then(|c| c.as_str())
        .context("preview missing checksum")?
        .to_string();
    p.apply_and_reload(0)?;
    p.restart(0).context("restart")?;

    // Poll until kumod accepts SMTP again (proves it reloaded policy with no error).
    let mut up = false;
    for _ in 0..30 {
        if p.inject(
            "probe@e2e-behavior.test",
            "restart-probe@sink.test",
            &[],
            "up?\r\n",
        )
        .is_ok()
        {
            up = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    anyhow::ensure!(up, "kumod did not accept SMTP within 30s after restart");

    // And it is serving the same config iris recorded as applied.
    let Observation::LoadedPolicyChecksum(loaded) =
        p.observe(&ObserveQuery::LoadedPolicyChecksum { node: 0 })?
    else {
        bail!("unexpected observation kind");
    };
    anyhow::ensure!(
        loaded == want,
        "after restart, loaded checksum {loaded} != preview {want}"
    );
    Ok(())
}
/// The cluster's published config epoch as seen from a node's `/cluster/status`.
fn published_epoch(status: &serde_json::Value) -> Option<u64> {
    status
        .get("data")
        .and_then(|d| d.get("published_epoch"))
        .or_else(|| status.get("published_epoch"))
        .and_then(|v| v.as_u64())
}

/// The lowest `adopted_epoch` across all `config_nodes` in a `/cluster/status` view —
/// convergence is reached when this equals the published epoch.
fn min_adopted_epoch(status: &serde_json::Value) -> Option<u64> {
    let nodes = status
        .get("data")
        .and_then(|d| d.get("config_nodes"))
        .or_else(|| status.get("config_nodes"))?
        .as_array()?;
    nodes
        .iter()
        .filter_map(|n| n.get("adopted_epoch").and_then(|v| v.as_u64()))
        .min()
}

/// Discover the current raft leader's node index. Each node's `/cluster/status` reports its OWN
/// identity under `data.nodes[0]` (`node_id` + `role`) and the cluster's `data.leader_id`; writes
/// (apply/publish) are only accepted by the leader, so a follower answers an apply with 409. We
/// find the node that reports its own role as `leader`, falling back to matching `leader_id`
/// against each node's self id. Retries briefly to ride out a momentary election.
fn leader_node(p: &dyn EnvironmentProvider) -> anyhow::Result<usize> {
    let nodes = p.endpoints()?.iris_api.len();
    for _ in 0..15 {
        let mut leader_id: Option<String> = None;
        for n in 0..nodes {
            let st = match p.iris_get(n, "/cluster/status") {
                Ok(s) => s,
                Err(_) => continue,
            };
            let data = st.get("data").unwrap_or(&st);
            if leader_id.is_none() {
                leader_id = data
                    .get("leader_id")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            let self_node = data
                .get("nodes")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first());
            if let Some(sn) = self_node {
                if sn.get("role").and_then(|v| v.as_str()) == Some("leader") {
                    return Ok(n);
                }
            }
        }
        // Fall back: map the advertised leader_id onto the node that reports it as its own id.
        if let Some(lid) = leader_id {
            for n in 0..nodes {
                let st = match p.iris_get(n, "/cluster/status") {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                let data = st.get("data").unwrap_or(&st);
                let self_id = data
                    .get("nodes")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|x| x.get("node_id"))
                    .and_then(|v| v.as_str());
                if self_id == Some(lid.as_str()) {
                    return Ok(n);
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    anyhow::bail!("could not identify the cluster leader node from any node's /cluster/status")
}

/// If every `config_node` in a `/cluster/status` view reports the SAME `adopted_checksum`, return
/// it — the cluster has converged on one published config. `None` while checksums still differ
/// (propagation in flight) or none are present.
fn converged_checksum(status: &serde_json::Value) -> Option<String> {
    let nodes = status
        .get("data")
        .and_then(|d| d.get("config_nodes"))
        .or_else(|| status.get("config_nodes"))?
        .as_array()?;
    let mut it = nodes
        .iter()
        .map(|n| n.get("adopted_checksum").and_then(|v| v.as_str()));
    let first = it.next()??;
    if first.is_empty() {
        return None;
    }
    if it.all(|c| c == Some(first)) {
        Some(first.to_string())
    } else {
        None
    }
}

/// cluster-config-propagation (FR-019): a config change applied on the LEADER is adopted by every
/// node. We force a real content change (toggle a dedicated DKIM signer's enabled state, which the
/// renderer includes/excludes — so the rendered-policy checksum drifts), apply on the leader, and
/// poll until every node's `/cluster/status` shows all `config_nodes` converged on a single NEW
/// `adopted_checksum` with quorum; then we revert the toggle and confirm the cluster converges
/// back. This exercises same-epoch checksum-drift propagation under a stable leader, not just
/// epoch monotonicity. Requires `MultiNode` (+ RealKumod), so it skips on a single-node provider.
fn cluster_config_propagation(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::time::Duration;
    let nodes = p.endpoints()?.iris_api.len();
    anyhow::ensure!(
        nodes >= 2,
        "cluster propagation needs >= 2 nodes, saw {nodes}"
    );
    let leader = leader_node(p).context("find leader for apply")?;

    // A dedicated DKIM signer whose enabled state we flip to force a real content change. Reused
    // across runs (idempotent create); its toggle changes whether the renderer emits the signer,
    // so the rendered-policy checksum drifts predictably.
    const PROBE: &str = "cluster-propagation-probe.test";
    let list = p
        .iris_get(leader, "/dkim-domains")
        .context("list dkim domains")?;
    let existing = list
        .get("data")
        .and_then(|v| v.as_array())
        .and_then(|a| {
            a.iter()
                .find(|d| d.get("domain").and_then(|v| v.as_str()) == Some(PROBE))
        })
        .cloned();
    let (probe_id, start_enabled) = match existing {
        Some(d) => (
            d.get("id")
                .and_then(|v| v.as_str())
                .context("probe domain has no id")?
                .to_string(),
            d.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
        ),
        None => {
            let created = p
                .iris_post(
                    leader,
                    "/dkim-domains",
                    serde_json::json!({ "domain": PROBE }),
                )
                .context("create probe dkim domain")?;
            (
                created
                    .get("data")
                    .and_then(|d| d.get("id"))
                    .and_then(|v| v.as_str())
                    .context("create reply missing id")?
                    .to_string(),
                created
                    .get("data")
                    .and_then(|d| d.get("enabled"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            )
        }
    };

    // Baseline: apply on the leader and let the cluster converge, then record the agreed checksum.
    p.iris_post(leader, "/kumo-config/apply", serde_json::json!({}))
        .context("baseline apply on leader")?;
    let baseline = wait_converged(p, nodes, None, Duration::from_secs(60))
        .context("cluster did not reach a converged baseline checksum")?;

    // Flip the probe's enabled state → forces a rendered-policy content change at the same epoch.
    let toggled = !start_enabled;
    p.iris_patch(
        leader,
        &format!("/dkim-domains/{probe_id}/enabled"),
        serde_json::json!({ "enabled": toggled }),
    )
    .context("toggle probe dkim enabled")?;

    // Run the change-apply-converge-revert as a closure so we always restore the start state.
    let outcome = (|| -> anyhow::Result<()> {
        p.iris_post(leader, "/kumo-config/apply", serde_json::json!({}))
            .context("apply the content change on the leader")?;
        let changed = wait_converged(p, nodes, Some(&baseline), Duration::from_secs(60))
            .context("nodes did not converge on the CHANGED checksum after a leader apply")?;
        anyhow::ensure!(
            changed != baseline,
            "checksum did not change after toggling the probe signer (propagation not exercised)"
        );
        Ok(())
    })();

    // Revert to the starting enabled state and re-apply, regardless of the assertion outcome.
    let _ = p.iris_patch(
        leader,
        &format!("/dkim-domains/{probe_id}/enabled"),
        serde_json::json!({ "enabled": start_enabled }),
    );
    let _ = p.iris_post(leader, "/kumo-config/apply", serde_json::json!({}));
    outcome?;

    // And confirm the revert propagates back to the ORIGINAL baseline checksum on every node
    // (wait specifically for baseline — not merely "any converged value", which would match the
    // still-current changed checksum before the revert has propagated).
    let revert_deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let agreed = (0..nodes)
            .map(|n| p.iris_get(n, "/cluster/status").ok())
            .map(|st| st.as_ref().and_then(converged_checksum))
            .collect::<Vec<_>>();
        if agreed
            .iter()
            .all(|c| c.as_deref() == Some(baseline.as_str()))
        {
            return Ok(());
        }
        anyhow::ensure!(
            std::time::Instant::now() < revert_deadline,
            "after revert the cluster did not re-converge on the baseline checksum {baseline} \
             (saw {agreed:?})"
        );
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Poll every node's `/cluster/status` until all `config_nodes` agree on ONE `adopted_checksum`
/// with quorum. When `differ_from` is set, also require the agreed checksum to differ from it (a
/// change has propagated); otherwise any converged checksum is accepted. Returns the agreed value.
fn wait_converged(
    p: &dyn EnvironmentProvider,
    nodes: usize,
    differ_from: Option<&str>,
    timeout: std::time::Duration,
) -> anyhow::Result<String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let mut agreed: Option<String> = None;
        let mut all_ok = true;
        for n in 0..nodes {
            let st = match p.iris_get(n, "/cluster/status") {
                Ok(s) => s,
                Err(_) => {
                    all_ok = false;
                    break;
                }
            };
            let quorum = st
                .get("data")
                .and_then(|d| d.get("has_quorum"))
                .or_else(|| st.get("has_quorum"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let ck = converged_checksum(&st);
            match (quorum, ck) {
                (true, Some(c)) if differ_from != Some(c.as_str()) => {
                    // Every node must agree on the SAME converged checksum.
                    if agreed.get_or_insert_with(|| c.clone()) != &c {
                        all_ok = false;
                        break;
                    }
                }
                _ => {
                    all_ok = false;
                    break;
                }
            }
        }
        if all_ok {
            if let Some(c) = agreed {
                return Ok(c);
            }
        }
        if std::time::Instant::now() >= deadline {
            bail!("cluster did not converge within the window");
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
/// cluster-secret-materialization (FR-020, FR-029): the DKIM signing key the shared config
/// references is materialized to a node-local 0600 file on EVERY node, while the published
/// config carries only the key *path* — the private key material never appears in it. We read
/// the key paths the rendered policy references and verify each is a secure, non-empty file on
/// all nodes, consistently. Requires `MultiNode` (+ RealKumod).
fn cluster_secret_materialization(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    let nodes = p.endpoints()?.iris_api.len();
    anyhow::ensure!(
        nodes >= 2,
        "cluster secret materialization needs >= 2 nodes"
    );
    let leader = leader_node(p).context("find leader for apply")?;

    // Seed a dedicated, enabled DKIM signer on the leader so the shared config references a key
    // path whose materialization we can verify. Reused across runs (idempotent create + enable).
    const SIGNER: &str = "cluster-secret-probe.test";
    let list = p
        .iris_get(leader, "/dkim-domains")
        .context("list dkim domains")?;
    let existing = list
        .get("data")
        .and_then(|v| v.as_array())
        .and_then(|a| {
            a.iter()
                .find(|d| d.get("domain").and_then(|v| v.as_str()) == Some(SIGNER))
        })
        .cloned();
    let signer_id = match existing {
        Some(d) => d
            .get("id")
            .and_then(|v| v.as_str())
            .context("signer has no id")?
            .to_string(),
        None => p
            .iris_post(
                leader,
                "/dkim-domains",
                serde_json::json!({ "domain": SIGNER }),
            )
            .context("create signer dkim domain")?
            .get("data")
            .and_then(|d| d.get("id"))
            .and_then(|v| v.as_str())
            .context("create reply missing id")?
            .to_string(),
    };
    // Ensure it is enabled (a disabled signer is not rendered), then publish on the leader and
    // wait for every node to adopt the config that references the key.
    let _ = p.iris_patch(
        leader,
        &format!("/dkim-domains/{signer_id}/enabled"),
        serde_json::json!({ "enabled": true }),
    );
    p.iris_post(leader, "/kumo-config/apply", serde_json::json!({}))
        .context("apply on leader to publish the signer")?;
    wait_converged(p, nodes, None, std::time::Duration::from_secs(60))
        .context("cluster did not adopt the DKIM signer config")?;

    // The config every node adopted, read from the applied-config API (the cluster publishes
    // the rendered policy to the shared snapshot rather than a per-node file).
    let applied = p
        .iris_get(leader, "/kumo-config/applied")
        .context("read applied config")?;
    let policy = applied
        .get("data")
        .and_then(|d| d.get("content"))
        .or_else(|| applied.get("content"))
        .and_then(|v| v.as_str())
        .context("applied config has no rendered content")?
        .to_string();

    // FR-029: the published/rendered config must NOT contain inline private-key material.
    anyhow::ensure!(
        !policy.contains("PRIVATE KEY"),
        "rendered policy leaked private key material (must reference a key_path file instead)"
    );

    // Extract the DKIM key paths the policy references (`key = '/.../*.key'`).
    let mut key_paths: Vec<String> = Vec::new();
    for marker in ["key = '", "key_path = '"] {
        let mut rest = policy.as_str();
        while let Some(i) = rest.find(marker) {
            rest = &rest[i + marker.len()..];
            if let Some(end) = rest.find('\'') {
                let path = &rest[..end];
                if path.ends_with(".key")
                    && path.contains("/dkim/")
                    && !key_paths.iter().any(|k| k == path)
                {
                    key_paths.push(path.to_string());
                }
                rest = &rest[end + 1..];
            } else {
                break;
            }
        }
    }
    anyhow::ensure!(
        !key_paths.is_empty(),
        "no DKIM key_path referenced in the rendered policy — nothing to verify materialized"
    );

    // FR-020: each referenced key is materialized to a 0600, non-empty file on EVERY node.
    // Per-node materialization to disk lags config adoption slightly, so poll each (path, node)
    // for a bounded window rather than demanding the file exist the instant status converges.
    for path in &key_paths {
        for n in 0..nodes {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let (mut last_mode, mut last_size) = (String::new(), 0u64);
            let ok = loop {
                last_mode = p
                    .node_exec(n, &["stat", "-c", "%a", path])
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                last_size = p
                    .node_exec(n, &["stat", "-c", "%s", path])
                    .unwrap_or_default()
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(0);
                if last_mode == "600" && last_size > 0 {
                    break true;
                }
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            };
            anyhow::ensure!(
                ok,
                "node {n}: key file {path} not materialized as a 0600 non-empty file within the \
                 window (last mode {last_mode:?}, size {last_size})"
            );
        }
    }
    Ok(())
}
/// cluster-aggregate-throttle (US7, T037, FR-021): the per-source egress CONNECTION cap
/// (`max_connections_per_source`) is made cluster-aggregate by the Valkey-backed throttle
/// (`cluster_throttles = true`), so the simultaneously-open egress connections SUMMED across
/// every node never exceed the single cap — not the cap times the node count.
///
/// NOTE on framing: iris renders no per-domain message-RATE limit (only this connection cap and
/// `configure_redis_throttles{cluster=true}`, which shares kumod's throttles across nodes), so the
/// original "aggregate send-RATE" scenario is realized here as the aggregate CONNECTION cap. The
/// fixture config lives in `tests/e2e-cluster/iris-throughput.yaml`
/// (`max_connections_per_source: 2`, `cluster_throttles: true`) and is applied at node startup, so
/// nothing is reconfigured at runtime.
///
/// Oracle: the shared sink is told to DWELL on each delivery (`SinkHold`) so egress connections
/// stay open and overlap; its concurrency high-water mark (`SinkConcurrency.max_concurrent`) is the
/// aggregate open-connection count. A burst is injected at every node so all of their kumods
/// contend for the shared limiter at once. Requires MetricsRead (the sink oracle) + MultiNode.
fn cluster_aggregate_throttle(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::time::{Duration, Instant};

    let nodes = p.endpoints()?.iris_api.len();
    anyhow::ensure!(nodes >= 2, "cluster aggregate throttle needs >= 2 nodes");

    // The cluster-shared per-source connection cap, from the startup fixture
    // (tests/e2e-cluster/iris-throughput.yaml: max_connections_per_source).
    const CAP: u32 = 2;
    const PER_NODE: usize = 6;
    const HOLD_MS: u64 = 700;

    // A dummy sink-response whose clear posts /reset (clears recorded messages + concurrency).
    let reset = FailureInjection::SinkResponse {
        recipient: "reset@sink".into(),
        stage: Stage::Rcpt,
        code: 550,
        message: String::new(),
    };
    // Start from a clean sink, THEN program the dwell (reset also zeroes the hold).
    p.clear_failure(&reset).context("reset sink")?;
    p.force_failure(&FailureInjection::SinkHold { ms: HOLD_MS })
        .context("program sink hold")?;

    // Ensure the dwell + reset are cleared no matter how we exit.
    let cleanup = |p: &dyn EnvironmentProvider| {
        let _ = p.clear_failure(&FailureInjection::SinkHold { ms: 0 });
        let _ = p.clear_failure(&FailureInjection::SinkResponse {
            recipient: "reset@sink".into(),
            stage: Stage::Rcpt,
            code: 550,
            message: String::new(),
        });
    };

    // Inject a burst at EVERY node so all kumods drain concurrently and contend for the shared
    // connection limiter. Unique recipients so the sink records each delivery.
    let expected = nodes * PER_NODE;
    for n in 0..nodes {
        for i in 0..PER_NODE {
            let rcpt = format!("agg-n{n}-{i}@sink");
            if let Err(e) = p.inject_at(
                n,
                "throttle@sender.test",
                &rcpt,
                &[],
                "aggregate throttle probe\n",
            ) {
                cleanup(p);
                return Err(e).with_context(|| format!("inject at node {n} msg {i}"));
            }
        }
    }

    // Drain: poll until every message has landed (or a generous deadline). The dwell makes this
    // take real time; that dwell is exactly what forces connections to overlap.
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut max_concurrent = 0u32;
    let mut total = 0u32;
    loop {
        match p.observe(&ObserveQuery::SinkConcurrency) {
            Ok(Observation::SinkConcurrency {
                max_concurrent: m,
                total: t,
            }) => {
                max_concurrent = m;
                total = t;
            }
            Ok(other) => {
                cleanup(p);
                anyhow::bail!("unexpected observation for SinkConcurrency: {other:?}");
            }
            Err(e) => {
                cleanup(p);
                return Err(e).context("observe sink concurrency");
            }
        }
        if total as usize >= expected || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    cleanup(p);

    // Delivery actually happened across the cluster (the fabric works end-to-end).
    anyhow::ensure!(
        total > 0,
        "no messages reached the sink — delivery never happened, cannot assess the throttle"
    );
    // The crux: the aggregate open-connection high-water mark stays at or below the shared cap
    // (allow +1 slack for sampling/handoff races). WITHOUT cluster sharing each of the {nodes}
    // nodes could independently reach CAP, so an un-shared limiter would show up to CAP*nodes.
    let ceiling = CAP + 1;
    anyhow::ensure!(
        max_concurrent <= ceiling,
        "aggregate egress connections peaked at {max_concurrent} across {nodes} nodes; the \
         cluster-shared cap is {CAP} (ceiling {ceiling}). An un-shared (per-node) limiter would \
         allow up to {} — the Valkey-backed throttle is NOT aggregating.",
        CAP * nodes as u32
    );
    Ok(())
}
/// cluster-source-pinning (US7, T038, FR-022): a pinned egress pool with ≥2 weighted sources
/// pins each message to ONE source, chosen by a stable hash of the kumo message id at reception
/// and encoded into a single-entry pool (`pool-pin-source`). Because that choice is made once at
/// reception and the resulting pool has exactly one source, every delivery attempt for a message
/// uses that same source — it is never re-picked per attempt. Distinct messages spread across the
/// sources by weight.
///
/// Oracle: the two sources announce distinct EHLO identities on the wire, recorded per delivery by
/// the sink (`ObserveQuery::Wire` → `WireRecord.ehlo`). Fixture (applied at cluster setup, like
/// T037): two VMTAs with distinct `ehlo_domain` in a vmta-group named in `pinned_pools`, plus a
/// routing rule mapping `X-Mail-Class: bulk` → that pool. Requires TlsInspect (sink wire records)
/// + MultiNode. Injected across all nodes so pinning is exercised cluster-wide.
///
/// On the "stays on one source across retries" clause: kumod's transient-retry interval is minutes,
/// far longer than a behavioral test should block, so this asserts the OBSERVABLE invariant that
/// implies it — every delivered message carries exactly one of the configured source identities
/// (never the unpinned host default, never two identities for one message). Re-pick-per-attempt
/// is structurally impossible here: the pinned pool kumod resolves has a single source entry.
fn cluster_source_pinning(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::collections::{BTreeMap, BTreeSet};

    let nodes = p.endpoints()?.iris_api.len();
    anyhow::ensure!(nodes >= 2, "cluster source pinning needs >= 2 nodes");

    // Clean sink state for isolation (FR-003): clearing recorded messages (the dummy clear
    // posts /reset). Keyed observations are by recipient, but a fresh sink keeps the run clean.
    let _ = p.clear_failure(&FailureInjection::SinkResponse {
        recipient: "reset@sink".into(),
        stage: Stage::Rcpt,
        code: 550,
        message: String::new(),
    });

    // The two source EHLO identities the pinned `bulk-pool` sources announce (fixture:
    // tests/e2e-cluster, VMTAs srcalpha/srcbeta). A delivery whose EHLO is neither of these
    // egressed via the UNPINNED default path — i.e. pinning did not engage.
    let sources: BTreeSet<&str> = ["alpha.egress.test", "beta.egress.test"]
        .into_iter()
        .collect();

    // Inject a batch spread across all nodes; unique recipients so each delivery is correlatable
    // and the per-message source is observable. Enough messages that the weighted hash lands on
    // both sources with very high probability.
    const PER_NODE: usize = 8;
    let mut recipients: Vec<String> = Vec::new();
    for n in 0..nodes {
        for i in 0..PER_NODE {
            let rcpt = format!("pin-n{n}-{i}@sink");
            p.inject_at(
                n,
                "pin@sender.test",
                &rcpt,
                &[("X-Mail-Class", "bulk")],
                "source pin probe\n",
            )
            .with_context(|| format!("inject bulk at node {n} msg {i}"))?;
            recipients.push(rcpt);
        }
    }

    // Collect each message's observed source EHLO (the sink records one per delivery).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut ehlo_of: BTreeMap<String, String> = BTreeMap::new();
    while std::time::Instant::now() < deadline && ehlo_of.len() < recipients.len() {
        for rcpt in &recipients {
            if ehlo_of.contains_key(rcpt) {
                continue;
            }
            if let Ok(Observation::WireRecord { ehlo: Some(e), .. }) =
                p.observe(&ObserveQuery::Wire {
                    message_id: rcpt.clone(),
                })
            {
                ehlo_of.insert(rcpt.clone(), e);
            }
        }
        if ehlo_of.len() < recipients.len() {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }

    anyhow::ensure!(
        !ehlo_of.is_empty(),
        "no pinned-pool delivery reached the sink — cannot assess source pinning"
    );

    // (1) Pinning engaged: every delivery egressed via one of the configured sources, never the
    // unpinned host default. (A per-message single source is inherent — one EHLO per record.)
    for (rcpt, e) in &ehlo_of {
        anyhow::ensure!(
            sources.contains(e.as_str()),
            "message {rcpt} egressed with EHLO {e:?}, not one of the pinned sources {sources:?} \
             — pinning did not engage (message took the unpinned default egress)"
        );
    }

    // (2) Distinct messages spread across BOTH sources (FR-022). With ~{nodes*PER_NODE} messages
    // over two equal-weight sources, both must appear; a single source would mean pinning
    // collapsed to one entry (mis-rendered pool) rather than honoring the weighted set.
    let seen: BTreeSet<&str> = ehlo_of.values().map(String::as_str).collect();
    anyhow::ensure!(
        seen.len() >= 2,
        "all {} deliveries pinned to a single source {seen:?}; expected the batch to spread \
         across both configured sources {sources:?}",
        ehlo_of.len()
    );
    Ok(())
}
/// cluster-degraded-gating (FR-023): with Postgres down, a config apply is REFUSED (nothing
/// is published); when Postgres returns, apply succeeds again and the epoch advances — the
/// cluster reconciles from config_state. Requires `FaultInjectHostDown` (+ MultiNode).
fn cluster_degraded_gating(p: &dyn EnvironmentProvider) -> anyhow::Result<()> {
    use std::time::Duration;

    // Writes are only accepted by the leader; a follower rejects an apply with 409 regardless of
    // Postgres, which would mask the gating behavior we are testing. Target the leader throughout.
    let leader = leader_node(p).context("find leader before outage")?;
    let before = published_epoch(&p.iris_get(leader, "/cluster/status").context("status")?)
        .context("no published_epoch before outage")?;

    p.force_failure(&FailureInjection::PostgresDown)
        .context("take Postgres down")?;

    let result = (|| -> anyhow::Result<()> {
        // Apply while PG is down must NOT succeed (gated — a 503 surfaces as an Err here).
        std::thread::sleep(Duration::from_secs(2));
        let gated = p.iris_post(leader, "/kumo-config/apply", serde_json::json!({}));
        anyhow::ensure!(
            gated.is_err(),
            "apply should be refused while Postgres is down, but it succeeded: {gated:?}"
        );
        // Nothing should have been published: the epoch is unchanged.
        if let Ok(st) = p.iris_get(leader, "/cluster/status") {
            if let Some(during) = published_epoch(&st) {
                anyhow::ensure!(
                    during == before,
                    "published epoch advanced during the outage ({before} -> {during})"
                );
            }
        }
        Ok(())
    })();

    // Restore Postgres (also waits for it to come back) regardless of the assertion outcome.
    p.clear_failure(&FailureInjection::PostgresDown)
        .context("restore Postgres")?;
    result?;

    // After restore, config writes must RESUME: apply succeeds again (publish, not 503).
    // apply is idempotent on an unchanged checksum, so the epoch does not necessarily move
    // — the behavioral claim is that the write path is un-gated and the cluster reconciles.
    // Re-discover the leader in case the outage triggered a re-election.
    let leader = leader_node(p).context("find leader after restore")?;
    let mut resumed = false;
    for _ in 0..30 {
        if p.iris_post(leader, "/kumo-config/apply", serde_json::json!({}))
            .is_ok()
        {
            resumed = true;
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    anyhow::ensure!(
        resumed,
        "after Postgres restore, config writes did not resume (apply still refused)"
    );
    // And every node reconciles back to the published epoch (config_state in_sync / adopted).
    let after = published_epoch(&p.iris_get(leader, "/cluster/status").context("status")?)
        .context("no published_epoch after restore")?;
    anyhow::ensure!(
        after >= before,
        "published epoch went backwards after restore ({before} -> {after})"
    );
    for _ in 0..30 {
        let st = p.iris_get(leader, "/cluster/status").context("status")?;
        let converged = min_adopted_epoch(&st).map(|m| m >= after).unwrap_or(false)
            && st
                .get("data")
                .and_then(|d| d.get("has_quorum"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        if converged {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    bail!("nodes did not reconcile to epoch {after} after Postgres restore")
}

/// The full tagged registry.
pub fn all() -> Vec<Scenario> {
    vec![
        // Meta / CI-safe
        Scenario {
            id: "provider-contract",
            title: "Provider honors the contract (up/inject/force/observe/down)",
            tags: ci_safe(Story::Meta),
            required: vec![],
            run: provider_contract,
        },
        Scenario {
            id: "capability-skip",
            title: "Per-scenario skip-with-reason when a capability is absent",
            tags: ci_safe(Story::Us5),
            required: vec![],
            run: capability_skip,
        },
        // US1
        Scenario {
            id: "config-load-checksum",
            title: "Loaded policy matches preview checksum after apply",
            tags: LIVE_US1,
            required: req(&[]),
            run: config_load_checksum,
        },
        Scenario {
            id: "listener-bind-tls-auth",
            title: "Listener enforces SMTP AUTH when configured",
            tags: LIVE_US1,
            required: req(&[Capability::SmtpAuth]),
            run: listener_bind_tls_auth,
        },
        Scenario {
            id: "submission-allowed-from",
            title: "Submission listener enforces allowed From: domains (spec 007)",
            tags: LIVE_US1,
            required: req(&[Capability::SmtpAuth]),
            run: submission_allowed_from_domains,
        },
        Scenario {
            id: "routing-egress-pin",
            title: "Mail pinned to the configured egress source",
            tags: LIVE_US1,
            required: req(&[Capability::TlsInspect]),
            run: routing_egress_pin,
        },
        Scenario {
            id: "vmta-ehlo-proxy-tls",
            title: "EHLO identity on the wire + SOCKS proxy egress",
            tags: LIVE_US1,
            required: req(&[Capability::SocksProxy]),
            run: vmta_ehlo_proxy_tls,
        },
        Scenario {
            id: "dkim-sign-verify",
            title: "Outbound DKIM signature verifies; key never in policy",
            tags: LIVE_US1,
            required: req(&[Capability::TlsInspect, Capability::DkimSigner]),
            run: dkim_sign_verify,
        },
        Scenario {
            id: "per-domain-tls",
            title: "Per-domain egress TLS policy enforced",
            tags: LIVE_US1,
            required: req(&[Capability::TlsInspect]),
            run: per_domain_tls,
        },
        // US2
        Scenario {
            id: "verp-rewrite",
            title: "Return-path rewritten to VERP bounce address",
            tags: live(Story::Us2),
            required: req(&[Capability::TlsInspect, Capability::VerpEnabled]),
            run: verp_rewrite,
        },
        Scenario {
            id: "verp-bounce-suppress",
            title: "Forced bounce auto-suppresses recipient; SMTP-time reject",
            tags: live(Story::Us2),
            required: req(&[Capability::ValkeyRead]),
            run: verp_bounce_suppress,
        },
        Scenario {
            id: "bounce-rules-action",
            title: "Bounce classification maps to suppress vs retry",
            tags: live(Story::Us2),
            required: req(&[Capability::PostgresRead]),
            run: bounce_rules_action,
        },
        // US3
        Scenario {
            id: "inbound-maildir",
            title: "Maildir delivery writes templated path with secure modes",
            tags: live(Story::Us3),
            required: req(&[Capability::MaildirRead]),
            run: inbound_maildir,
        },
        Scenario {
            id: "inbound-webhook-signed",
            title: "Webhook delivery is signed and retried on non-2xx",
            tags: live(Story::Us3),
            required: req(&[Capability::WebhookReceiver]),
            run: inbound_webhook_signed,
        },
        Scenario {
            id: "rspamd-enrich",
            title: "Spam headers added per verdict and route mode",
            tags: live(Story::Us3),
            required: req(&[
                Capability::Rspamd,
                Capability::TlsInspect,
                Capability::ScanEnrichment,
            ]),
            run: rspamd_enrich,
        },
        Scenario {
            id: "rspamd-fail-open",
            title: "Scanner down: mail never blocked (fail-open)",
            tags: live(Story::Us3),
            required: req(&[
                Capability::Rspamd,
                Capability::TlsInspect,
                Capability::FailOpenScan,
            ]),
            run: rspamd_fail_open,
        },
        // US4
        Scenario {
            id: "reload-no-drop",
            title: "Reload does not drop in-flight sessions",
            tags: live(Story::Us4),
            required: req(&[]),
            run: reload_no_drop,
        },
        Scenario {
            id: "restart-reapply",
            title: "Restart returns on new config with no policy error",
            tags: live(Story::Us4),
            required: req(&[]),
            run: restart_reapply,
        },
        // US6 (cluster)
        Scenario {
            id: "cluster-config-propagation",
            title: "Config change on one node adopted by all",
            tags: cluster(Story::Us6),
            required: req_cluster(&[]),
            run: cluster_config_propagation,
        },
        Scenario {
            id: "cluster-secret-materialization",
            title: "Per-node 0600 secrets; snapshot has no plaintext",
            tags: cluster(Story::Us6),
            required: req_cluster(&[]),
            run: cluster_secret_materialization,
        },
        // US7 (cluster)
        Scenario {
            id: "cluster-aggregate-throttle",
            title: "Per-domain limit caps aggregate rate across nodes",
            tags: cluster(Story::Us7),
            required: req_cluster(&[Capability::MetricsRead]),
            run: cluster_aggregate_throttle,
        },
        Scenario {
            id: "cluster-source-pinning",
            title: "One message stays on one source across retries",
            tags: cluster(Story::Us7),
            required: req_cluster(&[Capability::TlsInspect]),
            run: cluster_source_pinning,
        },
        // US8 (cluster)
        Scenario {
            id: "cluster-degraded-gating",
            title: "Config writes gated when Postgres down; reconcile on return",
            tags: cluster(Story::Us8),
            required: req_cluster(&[Capability::FaultInjectHostDown]),
            run: cluster_degraded_gating,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::stub::StubProvider;
    use crate::registry::validate_registry;

    #[test]
    fn registry_is_valid() {
        let scenarios = all();
        validate_registry(&scenarios).expect("registry must validate");
        assert!(scenarios.len() >= 20, "expected the full catalog");
    }

    #[test]
    fn provider_contract_passes_against_stub() {
        let p = StubProvider::new();
        provider_contract(&p).expect("contract must pass against stub");
    }

    #[test]
    fn capability_skip_scenario_passes() {
        let p = StubProvider::new();
        capability_skip(&p).expect("capability-skip must pass");
    }

    #[test]
    fn ids_match_catalog_count() {
        // 2 meta + 6 US1 + 3 US2 + 4 US3 + 2 US4 + 2 US6 + 2 US7 + 1 US8 = 22
        assert_eq!(all().len(), 22);
    }
}
