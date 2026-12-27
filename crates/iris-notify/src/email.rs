//! Email over SMTP.

use iris_core::{Destination, DomainError, DomainResult, Notification};
use lettre::message::header::ContentType;
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Certificate, Tls, TlsParameters};
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::Deserialize;

use crate::{address as network, LiveNotifier};

/// How the connection to the mail server is protected.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// Encrypt after connecting; usual on port 587.
    #[default]
    Starttls,
    /// Encrypted from the start; usual on port 465.
    Tls,
    None,
}

/// The `config` of an email channel. The password is the channel's secret.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmailConfig {
    pub smtp_host: String,
    pub smtp_port: u16,
    #[serde(default)]
    pub security: Security,
    /// Empty: no authentication.
    #[serde(default)]
    pub username: String,
    pub from: String,
}

fn address(field: &str, address: &str) -> DomainResult<Mailbox> {
    address
        .trim()
        .parse::<Address>()
        .map(|a| Mailbox::new(None, a))
        .map_err(|_| DomainError::validation(format!("{field} is not an email address")))
}

pub(crate) fn check(to: &Destination) -> DomainResult<EmailConfig> {
    let config: EmailConfig = serde_json::from_value(to.config.clone())
        .map_err(|e| DomainError::validation(format!("email settings: {e}")))?;
    address("target", &to.target)?;
    address("from", &config.from)?;
    if config.smtp_host.trim().is_empty() || config.smtp_port == 0 {
        return Err(DomainError::validation(
            "smtp_host and smtp_port are needed",
        ));
    }
    if !config.username.is_empty() {
        if config.security == Security::None {
            return Err(DomainError::validation(
                "a password is only sent over an encrypted connection",
            ));
        }
        if to.secret.is_none() {
            return Err(DomainError::validation("the password is missing"));
        }
    }
    Ok(config)
}

fn tls(notifier: &LiveNotifier, config: &EmailConfig) -> DomainResult<Tls> {
    if config.security == Security::None {
        return Ok(Tls::None);
    }
    let failed = |e| DomainError::internal(format!("TLS setup: {e}"));
    let mut parameters = TlsParameters::builder(config.smtp_host.trim().to_string());
    if let Some(ca) = &notifier.extra_ca {
        parameters = parameters.add_root_certificate(Certificate::from_pem(ca).map_err(failed)?);
    }
    let parameters = parameters.build().map_err(failed)?;
    Ok(match config.security {
        Security::Tls => Tls::Wrapper(parameters),
        _ => Tls::Required(parameters),
    })
}

pub(crate) async fn send(
    notifier: &LiveNotifier,
    to: &Destination,
    notification: &Notification,
) -> DomainResult<String> {
    let config = check(to)?;
    let id = notification.id.map(|id| format!("<{id}@iris.invalid>"));
    let message = Message::builder()
        .message_id(id)
        .from(address("from", &config.from)?)
        .to(address("target", &to.target)?)
        .subject(&notification.subject)
        .header(ContentType::TEXT_PLAIN)
        .body(notification.text.clone())
        .map_err(|e| DomainError::internal(format!("message: {e}")))?;

    // Relays in private networks are usual. Connect to the address that was checked.
    let host = config.smtp_host.trim();
    let addresses = network::resolve(host, config.smtp_port, true, notifier.timeout).await?;
    // IPv4 first: it is the one that works nearly everywhere.
    let server = addresses
        .iter()
        .find(|a| a.is_ipv4())
        .unwrap_or(&addresses[0]);

    let mut transport =
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(server.ip().to_string())
            .port(config.smtp_port)
            .tls(tls(notifier, &config)?)
            .timeout(Some(notifier.timeout));
    if let (false, Some(password)) = (config.username.is_empty(), &to.secret) {
        transport =
            transport.credentials(Credentials::new(config.username.clone(), password.clone()));
    }
    let failed = |reason: String| DomainError::upstream(format!("mail server: {reason}"));
    // The timeout above is for each command.
    let answer = tokio::time::timeout(notifier.timeout * 2, transport.build().send(message))
        .await
        .map_err(|_| failed("it did not answer in time".into()))?
        .map_err(|e| {
            let cause = std::error::Error::source(&e);
            failed(cause.map_or_else(|| e.to_string(), |c| format!("{e}: {c}")))
        })?;
    let text: Vec<_> = answer.message().collect();
    Ok(format!("{} {}", answer.code(), text.join(" ")))
}
