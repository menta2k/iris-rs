//! Shared TLS connector for the IMAP + POP3 fetchers. Uses rustls with the
//! webpki trust roots; the server name is validated against the certificate.

use std::sync::Arc;

use iris_core::{DomainError, DomainResult};
use tokio::net::TcpStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

/// Open a validated TLS connection to `host:port`.
pub async fn connect(host: &str, port: u16) -> DomainResult<TlsStream<TcpStream>> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));

    let server_name = ServerName::try_from(host.to_string())
        .map_err(|_| DomainError::validation("invalid mailbox host name"))?;
    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|e| DomainError::internal(format!("mailbox connect failed: {e}")))?;
    connector
        .connect(server_name, tcp)
        .await
        .map_err(|e| DomainError::internal(format!("mailbox TLS handshake failed: {e}")))
}
