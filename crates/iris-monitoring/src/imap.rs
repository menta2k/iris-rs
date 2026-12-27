//! IMAP: looks in INBOX and the spam folder. Messages stay unread.

use std::sync::Arc;

use async_imap::types::NameAttribute;
use async_imap::{Client, Session};
use futures::{StreamExt, TryStreamExt};
use iris_core::{DomainError, DomainResult};
use rustls::ClientConfig;
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use crate::{tls, Arrival, MailboxCredentials, Placement};

type ImapSession = Session<TlsStream<TcpStream>>;

/// Spam folders of servers that do not mark theirs as such.
const SPAM_FOLDERS: [&str; 7] = [
    "junk",
    "spam",
    "junk e-mail",
    "junk email",
    "junk mail",
    "bulk",
    "bulk mail",
];

fn failed(e: impl std::fmt::Display) -> DomainError {
    DomainError::upstream(format!("IMAP: {e}"))
}

async fn login(tls: Arc<ClientConfig>, creds: &MailboxCredentials) -> DomainResult<ImapSession> {
    let stream = tls::connect(tls, &creds.host, creds.port).await?;
    let mut client = Client::new(stream);
    client
        .read_response()
        .await
        .ok_or_else(|| failed("the server closed the connection"))?
        .map_err(failed)?;
    client
        .login(&creds.username, &creds.password)
        .await
        .map_err(|(e, _)| match e {
            async_imap::error::Error::No(text) => DomainError::upstream(format!(
                "the mailbox refused the user name or password: {text}"
            )),
            other => failed(other),
        })
}

pub(crate) async fn verify(tls: Arc<ClientConfig>, creds: &MailboxCredentials) -> DomainResult<()> {
    let mut session = login(tls, creds).await?;
    // The answer to logging out does not matter.
    let _ = session.logout().await;
    Ok(())
}

pub(crate) async fn find(
    tls: Arc<ClientConfig>,
    creds: &MailboxCredentials,
    tokens: &[String],
) -> DomainResult<Vec<Arrival>> {
    let mut session = login(tls, creds).await?;
    let mut found: Vec<Arrival> = Vec::new();
    let mut folders = vec![("INBOX".to_string(), Placement::Inbox)];
    let spam = spam_folders(&mut session).await?;
    folders.extend(spam.into_iter().map(|name| (name, Placement::Spam)));

    for (folder, placement) in folders {
        session.examine(&folder).await.map_err(failed)?;
        for token in tokens {
            if found.iter().any(|f| f.token == *token) {
                continue;
            }
            let query = format!("SUBJECT \"{token}\"");
            let ids = session.search(&query).await.map_err(failed)?;
            if let Some(id) = ids.into_iter().next() {
                found.push(Arrival {
                    token: token.clone(),
                    placement,
                    raw: message(&mut session, id).await?,
                });
            }
        }
    }
    let _ = session.logout().await;
    Ok(found)
}

async fn spam_folders(session: &mut ImapSession) -> DomainResult<Vec<String>> {
    let folders: Vec<_> = session
        .list(None, Some("*"))
        .await
        .map_err(failed)?
        .try_collect()
        .await
        .map_err(failed)?;
    Ok(folders
        .iter()
        .filter(|f| {
            let last = f.delimiter().and_then(|d| f.name().rsplit(d).next());
            let known = last.unwrap_or(f.name()).to_lowercase();
            !f.attributes().contains(&NameAttribute::NoSelect)
                && (f.attributes().contains(&NameAttribute::Junk)
                    || SPAM_FOLDERS.contains(&known.as_str()))
        })
        .map(|f| f.name().to_string())
        .collect())
}

async fn message(session: &mut ImapSession, id: u32) -> DomainResult<String> {
    let mut stream = session
        .fetch(id.to_string(), "BODY.PEEK[]")
        .await
        .map_err(failed)?;
    let mut raw = String::new();
    while let Some(item) = stream.next().await {
        if let Some(body) = item.map_err(failed)?.body() {
            raw = String::from_utf8_lossy(body).into_owned();
        }
    }
    Ok(raw)
}
