//! TLS for mailboxes. The certificate has to be valid for the host name.

use std::sync::Arc;

use iris_core::{DomainError, DomainResult};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

/// Trust the public authorities and those in `extra_ca`, which is PEM.
///
/// # Errors
/// If `extra_ca` holds no usable certificate.
pub fn config(extra_ca: Option<&[u8]>) -> DomainResult<Arc<ClientConfig>> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(mut pem) = extra_ca {
        let certificates: Vec<_> = rustls_pemfile::certs(&mut pem)
            .collect::<Result<_, _>>()
            .map_err(|e| DomainError::validation(format!("extra authorities: {e}")))?;
        let (added, _) = roots.add_parsable_certificates(certificates);
        if added == 0 {
            return Err(DomainError::validation(
                "the file with extra authorities has no usable certificate",
            ));
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| DomainError::internal(format!("TLS setup: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

pub(crate) async fn connect(
    config: Arc<ClientConfig>,
    host: &str,
    port: u16,
) -> DomainResult<TlsStream<TcpStream>> {
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|_| DomainError::validation("invalid mailbox host name"))?;
    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|e| DomainError::upstream(format!("cannot connect to {host}:{port}: {e}")))?;
    TlsConnector::from(config)
        .connect(server_name, tcp)
        .await
        .map_err(|e| DomainError::upstream(format!("no secure connection to {host}:{port}: {e}")))
}
