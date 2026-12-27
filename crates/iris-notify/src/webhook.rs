//! Webhooks: a signed JSON document sent with POST.

use std::net::{IpAddr, SocketAddr};

use hmac::{Hmac, Mac};
use iris_core::{Destination, DomainError, DomainResult, Notification};
use reqwest::{redirect, Certificate, Client, Response, Url};
use serde_json::json;
use sha2::Sha256;

use crate::{address, LiveNotifier};

/// Shorter secrets could be guessed.
pub const MIN_SECRET_CHARS: usize = 16;
/// How much of an answer is shown.
const MAX_ANSWER_CHARS: usize = 200;
const MAX_ANSWER_BYTES: usize = 4096;

pub(crate) fn check(notifier: &LiveNotifier, to: &Destination) -> DomainResult<(Url, String)> {
    let invalid = |reason: &str| DomainError::validation(reason);
    let url = Url::parse(to.target.trim()).map_err(|_| invalid("target is not a URL"))?;
    match url.scheme() {
        "https" => {}
        "http" if notifier.allow_http => {}
        "http" => return Err(invalid("a webhook must use https")),
        _ => return Err(invalid("target is not a web address")),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("target must not contain a user name or password"));
    }
    if let Some(ip) = literal(&url) {
        permitted(notifier, ip)?;
    }
    let secret = to.secret.clone().unwrap_or_default();
    if secret.chars().count() < MIN_SECRET_CHARS {
        return Err(DomainError::validation(format!(
            "a webhook needs a signing secret of at least {MIN_SECRET_CHARS} characters"
        )));
    }
    Ok((url, secret))
}

/// The address, if the URL has one instead of a name.
fn literal(url: &Url) -> Option<IpAddr> {
    url.host_str()?.trim_matches(['[', ']']).parse().ok()
}

fn permitted(notifier: &LiveNotifier, ip: IpAddr) -> DomainResult<()> {
    match address::refusal(ip, notifier.allow_private) {
        None => Ok(()),
        Some(reason) => Err(DomainError::validation(format!(
            "webhooks to {ip} are refused, because it {reason}"
        ))),
    }
}

/// The addresses of the host, all of which have to be permitted.
async fn resolve(notifier: &LiveNotifier, url: &Url) -> DomainResult<Vec<SocketAddr>> {
    let port = url.port_or_known_default().unwrap_or(443);
    if let Some(ip) = literal(url) {
        permitted(notifier, ip)?;
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let host = url.host_str().unwrap_or_default();
    let unknown = |e: String| DomainError::upstream(format!("cannot resolve {host}: {e}"));
    let found = tokio::time::timeout(notifier.timeout, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| unknown("no answer in time".into()))?
        .map_err(|e| unknown(e.to_string()))?;
    let addresses: Vec<_> = found.collect();
    for a in &addresses {
        permitted(notifier, a.ip())?;
    }
    if addresses.is_empty() {
        return Err(unknown("it has no address".into()));
    }
    Ok(addresses)
}

fn client(notifier: &LiveNotifier, url: &Url, addresses: &[SocketAddr]) -> DomainResult<Client> {
    let failed = |e: reqwest::Error| DomainError::internal(format!("HTTP client: {e}"));
    // Connect to what was checked: a second lookup could give another address, and
    // a proxy or redirect could lead anywhere.
    let mut builder = Client::builder()
        .user_agent("iris")
        .no_proxy()
        .redirect(redirect::Policy::none())
        .timeout(notifier.timeout)
        .resolve_to_addrs(url.host_str().unwrap_or_default(), addresses);
    if let Some(ca) = &notifier.extra_ca {
        for ca in Certificate::from_pem_bundle(ca).map_err(failed)? {
            builder = builder.add_root_certificate(ca);
        }
    }
    builder.build().map_err(failed)
}

fn signature(secret: &str, timestamp: i64, body: &str) -> DomainResult<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|_| DomainError::internal("unusable signing secret"))?;
    mac.update(format!("{timestamp}.{body}").as_bytes());
    Ok(format!(
        "sha256={}",
        hex::encode(mac.finalize().into_bytes())
    ))
}

/// The start of the answer, without reading all of a large one.
async fn answer(mut response: Response) -> String {
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        bytes.extend_from_slice(&chunk);
        if bytes.len() >= MAX_ANSWER_BYTES {
            break;
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    text.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_ANSWER_CHARS)
        .collect()
}

pub(crate) async fn send(
    notifier: &LiveNotifier,
    to: &Destination,
    notification: &Notification,
) -> DomainResult<String> {
    let (url, secret) = check(notifier, to)?;
    let addresses = resolve(notifier, &url).await?;
    let now = chrono::Utc::now();
    let body = json!({
        "id": uuid::Uuid::new_v4(), "event": notification.event,
        "subject": notification.subject, "text": notification.text,
        "sent_at": now.to_rfc3339(),
    })
    .to_string();
    let response = client(notifier, &url, &addresses)?
        .post(url)
        .header("Content-Type", "application/json")
        .header("X-Iris-Timestamp", now.timestamp())
        .header(
            "X-Iris-Signature",
            signature(&secret, now.timestamp(), &body)?,
        )
        .body(body)
        .send()
        .await
        .map_err(|e| {
            let reason = if e.is_timeout() {
                "it did not answer in time".to_string()
            } else {
                let e = e.without_url(); // it can contain a token
                let cause = std::error::Error::source(&e);
                cause.map_or_else(|| e.to_string(), |c| format!("{e}: {c}"))
            };
            DomainError::upstream(format!("webhook: {reason}"))
        })?;
    let status = response.status();
    if status.is_redirection() {
        return Err(DomainError::upstream(format!(
            "webhook: it answered with a redirect ({status}); enter the final address"
        )));
    }
    let text = format!("{status} {}", answer(response).await);
    if status.is_success() {
        Ok(text.trim_end().to_string())
    } else {
        Err(DomainError::upstream(format!(
            "webhook: {}",
            text.trim_end()
        )))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_signature_covers_time_and_body() {
        // printf '1700000000.{}' | openssl dgst -sha256 -hmac 0123456789abcdef
        let expected = "sha256=e4f8e2ecae2295b2ddb2f0b5584c8275e226c0ebe9b3b819e70156bb67122e3e";
        let signature = super::signature("0123456789abcdef", 1_700_000_000, "{}").unwrap();
        assert_eq!(signature, expected);
    }
}
