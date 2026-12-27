//! Picks IMAP or POP3 for an account and limits how long it may take.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult};
use rustls::ClientConfig;

use crate::{imap, pop3, tls, Arrival, MailboxCredentials, MailboxFetcher};

const TIMEOUT: Duration = Duration::from_secs(30);

/// Real mailboxes over TLS.
#[derive(Debug, Clone)]
pub struct ProtocolFetcher {
    tls: Arc<ClientConfig>,
    timeout: Duration,
}

impl ProtocolFetcher {
    /// `extra_ca`: authorities to trust besides the public ones, as PEM.
    ///
    /// # Errors
    /// If `extra_ca` holds no usable certificate.
    pub fn new(extra_ca: Option<&[u8]>) -> DomainResult<Self> {
        Ok(Self {
            tls: tls::config(extra_ca)?,
            timeout: TIMEOUT,
        })
    }

    #[must_use]
    pub fn with_timeout(self, timeout: Duration) -> Self {
        Self { timeout, ..self }
    }

    async fn limited<T>(
        &self,
        creds: &MailboxCredentials,
        work: impl Future<Output = DomainResult<T>>,
    ) -> DomainResult<T> {
        tokio::time::timeout(self.timeout, work)
            .await
            .unwrap_or_else(|_| {
                Err(DomainError::upstream(format!(
                    "{}:{} did not answer within {} seconds",
                    creds.host,
                    creds.port,
                    self.timeout.as_secs()
                )))
            })
    }
}

fn unsupported(protocol: &str) -> DomainError {
    DomainError::validation(format!("unsupported mailbox protocol {protocol:?}"))
}

#[async_trait]
impl MailboxFetcher for ProtocolFetcher {
    async fn verify(&self, creds: &MailboxCredentials) -> DomainResult<()> {
        let tls = self.tls.clone();
        self.limited(creds, async {
            match creds.protocol.as_str() {
                "imap" => imap::verify(tls, creds).await,
                "pop3" => pop3::verify(tls, creds).await,
                other => Err(unsupported(other)),
            }
        })
        .await
    }

    async fn find(
        &self,
        creds: &MailboxCredentials,
        tokens: &[String],
    ) -> DomainResult<Vec<Arrival>> {
        let tls = self.tls.clone();
        self.limited(creds, async {
            match creds.protocol.as_str() {
                "imap" => imap::find(tls, creds, tokens).await,
                "pop3" => pop3::find(tls, creds, tokens).await,
                other => Err(unsupported(other)),
            }
        })
        .await
    }
}
