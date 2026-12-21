//! Real IMAP-over-TLS fetcher (US6). Connects, authenticates, then searches
//! INBOX and the Junk/Spam folder for the probe token to determine placement.

use async_imap::Client;
use async_trait::async_trait;
use futures::StreamExt;
use iris_core::{DomainError, DomainResult};

use crate::{tls, MailboxCredentials, MailboxFetcher, Placement};

/// Folders commonly used for spam across providers; searched in order.
const SPAM_FOLDERS: &[&str] = &["Junk", "Spam", "[Gmail]/Spam", "Junk E-mail"];

#[derive(Debug, Default, Clone)]
pub struct ImapFetcher;

impl ImapFetcher {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

fn imap_err(e: impl std::fmt::Display) -> DomainError {
    DomainError::internal(format!("imap error: {e}"))
}

#[async_trait]
impl MailboxFetcher for ImapFetcher {
    async fn verify(&self, creds: &MailboxCredentials) -> DomainResult<()> {
        let stream = tls::connect(&creds.host, creds.port).await?;
        let client = Client::new(stream);
        let mut session = client
            .login(&creds.username, &creds.password)
            .await
            .map_err(|(e, _)| imap_err(e))?;
        session.logout().await.map_err(imap_err)?;
        Ok(())
    }

    async fn fetch_placement(
        &self,
        creds: &MailboxCredentials,
        token: &str,
    ) -> DomainResult<(Placement, Option<String>)> {
        let stream = tls::connect(&creds.host, creds.port).await?;
        let client = Client::new(stream);
        let mut session = client
            .login(&creds.username, &creds.password)
            .await
            .map_err(|(e, _)| imap_err(e))?;

        // Search INBOX first, then known spam folders.
        let query = format!("SUBJECT \"{token}\"");
        let mut found: Option<(Placement, Option<String>)> = None;

        for (folder, placement) in std::iter::once(("INBOX", Placement::Inbox))
            .chain(SPAM_FOLDERS.iter().map(|f| (*f, Placement::Spam)))
        {
            if session.select(folder).await.is_err() {
                continue; // folder may not exist on this provider
            }
            let ids = match session.search(&query).await {
                Ok(ids) => ids,
                Err(_) => continue,
            };
            if let Some(&uid) = ids.iter().next() {
                let raw = fetch_raw(&mut session, uid).await.ok().flatten();
                found = Some((placement, raw));
                break;
            }
        }

        session.logout().await.map_err(imap_err)?;
        Ok(found.unwrap_or((Placement::Missing, None)))
    }
}

async fn fetch_raw<T>(
    session: &mut async_imap::Session<T>,
    uid: u32,
) -> DomainResult<Option<String>>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    let mut stream = session
        .fetch(uid.to_string(), "RFC822")
        .await
        .map_err(imap_err)?;
    if let Some(item) = stream.next().await {
        let fetch = item.map_err(imap_err)?;
        if let Some(body) = fetch.body() {
            return Ok(Some(String::from_utf8_lossy(body).into_owned()));
        }
    }
    Ok(None)
}
