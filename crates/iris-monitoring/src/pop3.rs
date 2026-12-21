//! Minimal POP3-over-TLS fetcher (US6). POP3 exposes a single maildrop (no
//! folders), so placement is inbox-or-missing: a probe retrieved from the
//! maildrop is treated as inbox; absence is missing.

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;

use crate::{tls, MailboxCredentials, MailboxFetcher, Placement};

#[derive(Debug, Default, Clone)]
pub struct Pop3Fetcher;

impl Pop3Fetcher {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

fn pop_err(e: impl std::fmt::Display) -> DomainError {
    DomainError::internal(format!("pop3 error: {e}"))
}

struct Pop3Conn {
    reader: BufReader<TlsStream<TcpStream>>,
}

impl Pop3Conn {
    async fn connect(creds: &MailboxCredentials) -> DomainResult<Self> {
        let stream = tls::connect(&creds.host, creds.port).await?;
        let mut conn = Self {
            reader: BufReader::new(stream),
        };
        conn.read_status().await?; // greeting
        conn.command(&format!("USER {}", creds.username)).await?;
        conn.command(&format!("PASS {}", creds.password)).await?;
        Ok(conn)
    }

    /// Send a command and require a `+OK` status line.
    async fn command(&mut self, line: &str) -> DomainResult<String> {
        self.reader
            .get_mut()
            .write_all(format!("{line}\r\n").as_bytes())
            .await
            .map_err(pop_err)?;
        self.read_status().await
    }

    async fn read_status(&mut self) -> DomainResult<String> {
        let mut line = String::new();
        self.reader.read_line(&mut line).await.map_err(pop_err)?;
        if line.starts_with("+OK") {
            Ok(line)
        } else {
            Err(DomainError::internal(format!(
                "pop3 rejected: {}",
                line.trim()
            )))
        }
    }

    /// Read a dot-terminated multiline response body (status already consumed).
    async fn read_multiline(&mut self) -> DomainResult<String> {
        let mut body = String::new();
        loop {
            let mut line = String::new();
            if self.reader.read_line(&mut line).await.map_err(pop_err)? == 0 {
                break;
            }
            if line == ".\r\n" || line == ".\n" {
                break;
            }
            body.push_str(line.trim_end_matches(['\r', '\n']));
            body.push('\n');
        }
        Ok(body)
    }

    async fn message_count(&mut self) -> DomainResult<u32> {
        let status = self.command("STAT").await?;
        // "+OK <count> <size>"
        let count = status
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(0);
        Ok(count)
    }

    async fn retrieve(&mut self, index: u32) -> DomainResult<String> {
        self.command(&format!("RETR {index}")).await?;
        self.read_multiline().await
    }

    async fn quit(&mut self) -> DomainResult<()> {
        let _ = self.command("QUIT").await;
        Ok(())
    }
}

#[async_trait]
impl MailboxFetcher for Pop3Fetcher {
    async fn verify(&self, creds: &MailboxCredentials) -> DomainResult<()> {
        let mut conn = Pop3Conn::connect(creds).await?;
        conn.quit().await
    }

    async fn fetch_placement(
        &self,
        creds: &MailboxCredentials,
        token: &str,
    ) -> DomainResult<(Placement, Option<String>)> {
        let mut conn = Pop3Conn::connect(creds).await?;
        let count = conn.message_count().await?;
        // Scan newest-first (higher indices are more recent).
        let mut result = (Placement::Missing, None);
        for index in (1..=count).rev() {
            if let Ok(body) = conn.retrieve(index).await {
                if body.contains(token) {
                    result = (Placement::Inbox, Some(body));
                    break;
                }
            }
        }
        conn.quit().await?;
        Ok(result)
    }
}
