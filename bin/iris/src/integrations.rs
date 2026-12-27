//! Chooses the real or simulated side of every integration (spec 010 D4).

use std::sync::Arc;

use anyhow::Context;
use iris_acme::{AcmeClient, Cloudflare, Propagation};
use iris_config::Config;
use iris_core::repo::OutboundRepository;
use iris_core::{IntegrationMode, IntegrationStatus};
use iris_monitoring::{MailboxFetcher, ProtocolFetcher, StubFetcher};
use iris_mta::{Destination, SmtpSubmitter, StubSubmitter, Submitter, Target};
use iris_notify::LiveNotifier;
use iris_workers::DnsProviders;

/// How injected messages and probes reach the mail server.
pub fn submitter(cfg: &Config, listeners: Arc<dyn OutboundRepository>) -> Arc<dyn Submitter> {
    if cfg.kumomta.stub {
        return Arc::new(StubSubmitter);
    }
    let destination = fixed_target(cfg).map_or_else(
        || Destination::Listener {
            repo: listeners,
            node_id: cfg
                .cluster
                .enabled
                .then(|| cfg.cluster.node_id.trim().to_string()),
        },
        Destination::Fixed,
    );
    tracing::info!(?destination, "injection hands messages to KumoMTA");
    Arc::new(SmtpSubmitter::new(destination))
}

/// The configured address. Its form was checked when the configuration was loaded.
fn fixed_target(cfg: &Config) -> Option<Target> {
    let (host, port) = cfg.injection.smtp_addr.trim().rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    let local = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    Some(Target {
        host: host.to_string(),
        port: port.parse().ok()?,
        encrypt: cfg.injection.smtp_auth || !local,
        authenticate: cfg.injection.smtp_auth,
        verify_certificate: !local && !cfg.injection.tls_insecure,
    })
}

/// Additional authorities to trust, as PEM.
fn extra_ca(cfg: &Config) -> anyhow::Result<Option<Vec<u8>>> {
    let path = cfg.integrations.ca_file.trim();
    if path.is_empty() {
        return Ok(None);
    }
    std::fs::read(path)
        .map(Some)
        .with_context(|| format!("integrations.ca_file {path}"))
}

/// How monitored mailboxes are read.
pub fn mailboxes(cfg: &Config) -> anyhow::Result<Arc<dyn MailboxFetcher>> {
    let status = cfg.integration_settings().mailbox_status();
    if status.mode == IntegrationMode::Live {
        let ca = extra_ca(cfg)?;
        Ok(Arc::new(ProtocolFetcher::new(ca.as_deref())?))
    } else {
        Ok(Arc::new(StubFetcher::new()))
    }
}

/// The client for the certificate authority.
pub fn authority(cfg: &Config) -> anyhow::Result<AcmeClient> {
    let propagation = Propagation {
        servers: cfg.integrations.dns_servers().map_err(anyhow::Error::msg)?,
        ..Propagation::default()
    };
    Ok(AcmeClient::new(extra_ca(cfg)?.as_deref(), propagation)?)
}

/// Connects to the DNS provider that validates a certificate. Cloudflare is the
/// only driver.
pub fn dns_providers(cfg: &Config) -> DnsProviders {
    let url = cfg.integrations.cloudflare_api_url.clone();
    Arc::new(move |token| Ok(Box::new(Cloudflare::new(&url, token)?)))
}

/// Delivers notifications.
pub fn notifier(cfg: &Config) -> anyhow::Result<LiveNotifier> {
    Ok(LiveNotifier {
        extra_ca: extra_ca(cfg)?,
        allow_http: cfg.integrations.webhook_allow_http,
        allow_private: cfg.integrations.webhook_allow_private,
        ..LiveNotifier::default()
    })
}

/// Say at startup what is real, so that a simulation is never a surprise.
pub fn log_modes(cfg: &Config) {
    let settings = cfg.integration_settings();
    let log = |name: &str, status: &IntegrationStatus| {
        tracing::info!(mode = ?status.mode, reason = status.reason.as_deref(), "{name} integration");
    };
    log("mailbox", &settings.mailbox_status());
    // Whether these two are set up is only known from the database, and can change.
    log("certificates", &settings.certificates_status(true, true));
    log("notifications", &settings.notifications_status(true));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(addr: &str) -> Option<(String, u16, bool, bool)> {
        let mut cfg = Config::default();
        cfg.injection.smtp_addr = addr.into();
        fixed_target(&cfg).map(|t| (t.host, t.port, t.encrypt, t.verify_certificate))
    }

    #[test]
    fn a_configured_address_is_encrypted_unless_it_is_local() {
        assert_eq!(target(""), None);
        let local = |host: &str| Some((host.to_string(), 587, false, false));
        assert_eq!(target("127.0.0.1:587"), local("127.0.0.1"));
        assert_eq!(target("[::1]:587"), local("::1"));
        let remote = Some(("mx.example".to_string(), 25, true, true));
        assert_eq!(target("mx.example:25"), remote);
    }
}
