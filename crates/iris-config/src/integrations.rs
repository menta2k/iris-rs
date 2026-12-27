//! How Iris reaches the mail server and outside services (spec 010).

use std::net::SocketAddr;
use std::path::PathBuf;

use iris_core::IntegrationSetting;
use serde::Deserialize;

/// Where the injection API and inbox probes hand over messages.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct InjectionConfig {
    /// `host:port` of a submission listener. Empty: the first enabled submission
    /// listener of this node.
    pub smtp_addr: String,
    /// Authenticate with the injection credential at `smtp_addr`. A listener that
    /// Iris chooses itself says so on its own.
    pub smtp_auth: bool,
    /// Accept any certificate, or no encryption, at an address that is not local.
    /// Local ones are always trusted: KumoMTA creates its own by default.
    pub tls_insecure: bool,
}

impl InjectionConfig {
    pub(crate) fn apply_env(&mut self) {
        if let Ok(v) = std::env::var("IRIS_INJECTION_SMTP_ADDR") {
            self.smtp_addr = v;
        }
        for (name, setting) in [
            ("IRIS_INJECTION_SMTP_AUTH", &mut self.smtp_auth),
            ("IRIS_INJECTION_TLS_INSECURE", &mut self.tls_insecure),
        ] {
            if let Ok(v) = std::env::var(name) {
                *setting = v == "true" || v == "1";
            }
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let addr = self.smtp_addr.trim();
        let valid = addr.is_empty()
            || addr
                .rsplit_once(':')
                .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok());
        if valid {
            Ok(())
        } else {
            Err(format!("injection.smtp_addr \"{addr}\" is not host:port"))
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct IntegrationsConfig {
    pub mailbox: IntegrationSetting,
    pub certificates: IntegrationSetting,
    pub notifications: IntegrationSetting,
    /// PEM file with authorities to trust in addition to the public ones, for
    /// mailboxes, the certificate authority and webhooks.
    pub ca_file: String,
    /// `From` address of inbox probes. Empty: `probe@` the first DKIM domain.
    pub probe_sender: String,
    /// Where each node stores certificates, as `<domain>/fullchain.pem` and `key.pem`.
    pub certificate_dir: PathBuf,
    /// Ask these DNS servers (`ip:port`) whether a validation record is visible,
    /// instead of the authoritative servers of the domain.
    pub acme_dns_servers: Vec<String>,
    pub cloudflare_api_url: String,
    /// Blocklists asked by the RBL check.
    pub blocklists: Vec<String>,
    /// Allow webhooks without TLS.
    pub webhook_allow_http: bool,
    /// Allow webhooks to addresses in private networks.
    pub webhook_allow_private: bool,
    /// Problems in the environment, reported by `validate`.
    #[serde(skip)]
    env_problems: Vec<String>,
}

impl Default for IntegrationsConfig {
    fn default() -> Self {
        Self {
            mailbox: IntegrationSetting::Auto,
            certificates: IntegrationSetting::Auto,
            notifications: IntegrationSetting::Auto,
            ca_file: String::new(),
            probe_sender: String::new(),
            certificate_dir: "/opt/kumomta/etc/tls".into(),
            acme_dns_servers: Vec::new(),
            cloudflare_api_url: "https://api.cloudflare.com/client/v4".into(),
            blocklists: [
                "zen.spamhaus.org",
                "bl.spamcop.net",
                "b.barracudacentral.org",
            ]
            .map(String::from)
            .to_vec(),
            webhook_allow_http: false,
            webhook_allow_private: false,
            env_problems: Vec::new(),
        }
    }
}

impl IntegrationsConfig {
    pub(crate) fn apply_env(&mut self) {
        let mut problems = Vec::new();
        for (name, setting) in [
            ("IRIS_INTEGRATIONS_MAILBOX", &mut self.mailbox),
            ("IRIS_INTEGRATIONS_CERTIFICATES", &mut self.certificates),
            ("IRIS_INTEGRATIONS_NOTIFICATIONS", &mut self.notifications),
        ] {
            if let Ok(v) = std::env::var(name) {
                match v.parse() {
                    Ok(parsed) => *setting = parsed,
                    Err(e) => problems.push(format!("{name}: {e}")),
                }
            }
        }
        if let Ok(v) = std::env::var("IRIS_INTEGRATIONS_CA_FILE") {
            self.ca_file = v;
        }
        self.env_problems = problems;
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(problem) = self.env_problems.first() {
            return Err(problem.clone());
        }
        self.dns_servers().map(|_| ())
    }

    /// `acme_dns_servers` as addresses.
    ///
    /// # Errors
    /// Names the first entry that is not `ip:port`.
    pub fn dns_servers(&self) -> Result<Vec<SocketAddr>, String> {
        self.acme_dns_servers
            .iter()
            .map(|s| {
                s.trim()
                    .parse()
                    .map_err(|_| format!("integrations.acme_dns_servers: \"{s}\" is not ip:port"))
            })
            .collect()
    }
}
