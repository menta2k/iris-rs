//! POP3. It has no folders, so where a message arrived is not known.

use std::sync::Arc;

use iris_core::{DomainError, DomainResult};
use rustls::ClientConfig;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use crate::{tls, Arrival, MailboxCredentials, Placement};

/// How many of the newest messages are looked at.
const NEWEST: u32 = 200;

/// Limits what a faulty server can make Iris keep in memory.
const MAX_LINE_BYTES: u64 = 1 << 20;
const MAX_TEXT_BYTES: usize = 10 << 20;

fn failed(e: impl std::fmt::Display) -> DomainError {
    DomainError::upstream(format!("POP3: {e}"))
}

struct Connection {
    stream: BufReader<TlsStream<TcpStream>>,
}

impl Connection {
    async fn login(tls: Arc<ClientConfig>, creds: &MailboxCredentials) -> DomainResult<Self> {
        if [&creds.username, &creds.password]
            .iter()
            .any(|s| s.contains(['\r', '\n']))
        {
            return Err(DomainError::validation(
                "a mailbox user name or password cannot have line breaks",
            ));
        }
        let stream = tls::connect(tls, &creds.host, creds.port).await?;
        let mut connection = Self {
            stream: BufReader::new(stream),
        };
        connection.status().await?;
        let refused = |e: DomainError| {
            let text = format!("the mailbox refused the user name or password: {e}");
            DomainError::upstream(text)
        };
        connection
            .command(&format!("USER {}", creds.username))
            .await
            .map_err(refused)?;
        connection
            .command(&format!("PASS {}", creds.password))
            .await
            .map_err(refused)?;
        Ok(connection)
    }

    async fn line(&mut self) -> DomainResult<String> {
        // Servers send any character set.
        let mut line = Vec::new();
        let mut limited = (&mut self.stream).take(MAX_LINE_BYTES);
        let read = limited.read_until(b'\n', &mut line).await;
        if read.map_err(failed)? == 0 {
            return Err(failed("the server closed the connection"));
        }
        if !line.ends_with(b"\n") {
            return Err(failed("incomplete or too long line"));
        }
        let text = String::from_utf8_lossy(&line);
        Ok(text.trim_end_matches(['\r', '\n']).to_string())
    }

    async fn status(&mut self) -> DomainResult<String> {
        let line = self.line().await?;
        if line.starts_with("+OK") {
            Ok(line)
        } else {
            Err(failed(line))
        }
    }

    async fn command(&mut self, command: &str) -> DomainResult<String> {
        self.stream
            .get_mut()
            .write_all(format!("{command}\r\n").as_bytes())
            .await
            .map_err(failed)?;
        self.status().await
    }

    /// A command that is answered with text up to a line with a dot.
    async fn text(&mut self, command: &str) -> DomainResult<String> {
        self.command(command).await?;
        let mut text = String::new();
        loop {
            let line = self.line().await?;
            if line == "." {
                return Ok(text);
            }
            // The server doubles a leading dot.
            text.push_str(line.strip_prefix('.').unwrap_or(&line));
            text.push('\n');
            if text.len() > MAX_TEXT_BYTES {
                return Err(failed("the message is too large"));
            }
        }
    }

    async fn count(&mut self) -> DomainResult<u32> {
        let status = self.command("STAT").await?;
        let count = status.split_whitespace().nth(1);
        count
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| failed(format!("unexpected answer {status:?}")))
    }
}

pub(crate) async fn verify(tls: Arc<ClientConfig>, creds: &MailboxCredentials) -> DomainResult<()> {
    let mut connection = Connection::login(tls, creds).await?;
    let _ = connection.command("QUIT").await;
    Ok(())
}

pub(crate) async fn find(
    tls: Arc<ClientConfig>,
    creds: &MailboxCredentials,
    tokens: &[String],
) -> DomainResult<Vec<Arrival>> {
    let mut connection = Connection::login(tls, creds).await?;
    let count = connection.count().await?;
    let mut found: Vec<Arrival> = Vec::new();
    for number in (1..=count).rev().take(NEWEST as usize) {
        if found.len() == tokens.len() {
            break;
        }
        let headers = connection.text(&format!("TOP {number} 0")).await?;
        if let Some(token) = tokens.iter().find(|t| headers.contains(t.as_str())) {
            found.push(Arrival {
                token: token.clone(),
                placement: Placement::Unknown,
                raw: connection.text(&format!("RETR {number}")).await?,
            });
        }
    }
    let _ = connection.command("QUIT").await;
    Ok(found)
}
