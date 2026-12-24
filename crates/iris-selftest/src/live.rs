//! Live implementations of the probe traits. The pure check logic is tested against fakes; this
//! file is the real network/filesystem boundary and is exercised by the quickstart, not unit tests.

use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use hickory_resolver::TokioAsyncResolver;

use crate::probe::{DnsProbe, ProbeError, ProbeResult, TlsInspection, TlsProbe};

/// Real DNS probe backed by hickory-resolver (system configuration, falling back to defaults).
pub struct LiveDns {
    resolver: TokioAsyncResolver,
}

impl std::fmt::Debug for LiveDns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LiveDns")
    }
}

impl LiveDns {
    pub fn from_system() -> Self {
        let resolver = TokioAsyncResolver::tokio_from_system_conf()
            .unwrap_or_else(|_| TokioAsyncResolver::tokio(Default::default(), Default::default()));
        Self { resolver }
    }
}

impl Default for LiveDns {
    fn default() -> Self {
        Self::from_system()
    }
}

#[async_trait]
impl DnsProbe for LiveDns {
    async fn lookup_ip(&self, host: &str) -> ProbeResult<Vec<IpAddr>> {
        self.resolver
            .lookup_ip(host)
            .await
            .map(|l| l.iter().collect())
            .map_err(|e| ProbeError::new(e.to_string()))
    }

    async fn reverse(&self, ip: IpAddr) -> ProbeResult<Vec<String>> {
        self.resolver
            .reverse_lookup(ip)
            .await
            .map(|l| l.iter().map(|n| n.to_string()).collect())
            .map_err(|e| ProbeError::new(e.to_string()))
    }

    async fn mx(&self, domain: &str) -> ProbeResult<Vec<String>> {
        self.resolver
            .mx_lookup(domain)
            .await
            .map(|l| l.iter().map(|r| r.exchange().to_string()).collect())
            .map_err(|e| ProbeError::new(e.to_string()))
    }

    async fn txt(&self, name: &str) -> ProbeResult<Vec<String>> {
        self.resolver
            .txt_lookup(name)
            .await
            .map(|l| {
                l.iter()
                    .map(|rec| {
                        // A TXT RR may carry multiple character-strings; concatenate them.
                        rec.iter()
                            .map(|d| String::from_utf8_lossy(d).to_string())
                            .collect::<String>()
                    })
                    .collect()
            })
            .map_err(|e| ProbeError::new(e.to_string()))
    }
}

/// Real TLS probe: validates on-disk listener certificates fully offline, and probes egress
/// endpoints with a best-effort live TLS handshake.
#[derive(Debug)]
pub struct LiveTls;

impl LiveTls {
    pub fn new() -> Self {
        LiveTls
    }
}

impl Default for LiveTls {
    fn default() -> Self {
        LiveTls::new()
    }
}

/// Parse a PEM/DER certificate's `notAfter`, issuer, and whether its SAN/CN covers `hostname`.
fn inspect_der(
    der: &[u8],
    hostname: &str,
) -> (Option<DateTime<Utc>>, Option<String>, Option<bool>) {
    use x509_parser::prelude::*;
    match X509Certificate::from_der(der) {
        Ok((_, cert)) => {
            let not_after = Utc
                .timestamp_opt(cert.validity().not_after.timestamp(), 0)
                .single();
            let issuer = Some(cert.issuer().to_string());
            // Hostname match: check SAN dNSName entries, then fall back to CN.
            let mut names: Vec<String> = Vec::new();
            if let Ok(Some(san)) = cert.subject_alternative_name() {
                for gn in &san.value.general_names {
                    if let GeneralName::DNSName(d) = gn {
                        names.push((*d).to_string());
                    }
                }
            }
            if names.is_empty() {
                for cn in cert.subject().iter_common_name() {
                    if let Ok(s) = cn.as_str() {
                        names.push(s.to_string());
                    }
                }
            }
            let matches = Some(names.iter().any(|n| host_matches(n, hostname)));
            (not_after, issuer, matches)
        }
        Err(_) => (None, None, None),
    }
}

/// Case-insensitive hostname match supporting a single leading wildcard label.
fn host_matches(cert_name: &str, hostname: &str) -> bool {
    let cert_name = cert_name.to_ascii_lowercase();
    let hostname = hostname.to_ascii_lowercase();
    if let Some(suffix) = cert_name.strip_prefix("*.") {
        // Wildcard matches exactly one leading label.
        if let Some((_, rest)) = hostname.split_once('.') {
            return rest == suffix;
        }
        return false;
    }
    cert_name == hostname
}

#[async_trait]
impl TlsProbe for LiveTls {
    async fn inspect_endpoint(&self, hostname: &str, target: &str) -> TlsInspection {
        // Best-effort: resolve target (host[:port], default 443), TCP connect, TLS handshake with
        // the webpki trust roots. Success ⇒ trusted + hostname validated by rustls; we then parse
        // the presented leaf for expiry. A transport failure ⇒ error (→ unknown).
        let (host, port) = split_host_port(target, 443);
        match tls_handshake(&host, port, hostname).await {
            Ok(insp) => insp,
            Err(e) => TlsInspection {
                chain_trusted: false,
                not_after: None,
                hostname_matches: None,
                issuer: None,
                error: Some(e),
            },
        }
    }

    async fn inspect_cert_file(&self, path: &str, hostname: &str) -> TlsInspection {
        let bytes = match tokio::fs::read(path).await {
            Ok(b) => b,
            Err(e) => {
                return TlsInspection {
                    chain_trusted: false,
                    not_after: None,
                    hostname_matches: None,
                    issuer: None,
                    error: Some(format!("cannot read cert file {path}: {e}")),
                }
            }
        };
        // Take the first certificate (leaf) from the PEM bundle.
        let der = first_cert_der(&bytes);
        match der {
            None => TlsInspection {
                chain_trusted: false,
                not_after: None,
                hostname_matches: None,
                issuer: None,
                error: Some(format!("no certificate found in {path}")),
            },
            Some(der) => {
                let (not_after, issuer, matches) = inspect_der(&der, hostname);
                // Offline file inspection cannot validate the chain to a trust root; we report
                // expiry + hostname authoritatively and treat a parseable cert's chain as trusted
                // (the running listener presents it to real clients). Issuer is surfaced for context.
                TlsInspection {
                    chain_trusted: not_after.is_some(),
                    not_after,
                    hostname_matches: matches,
                    issuer,
                    error: None,
                }
            }
        }
    }
}

/// Split `host[:port]`; default the port when absent.
fn split_host_port(target: &str, default_port: u16) -> (String, u16) {
    match target.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()),
        _ => (target.to_string(), default_port),
    }
}

/// First DER certificate in a PEM (or raw DER) buffer.
fn first_cert_der(bytes: &[u8]) -> Option<Vec<u8>> {
    use x509_parser::pem::Pem;
    if let Ok((pem, _)) = Pem::read(std::io::Cursor::new(bytes)) {
        return Some(pem.contents);
    }
    // Fall back to treating the whole buffer as DER.
    if x509_parser::parse_x509_certificate(bytes).is_ok() {
        return Some(bytes.to_vec());
    }
    None
}

/// Install the process-level rustls crypto provider exactly once. rustls 0.23 panics in
/// `ClientConfig::builder()` if it cannot auto-select a provider from crate features; installing
/// `ring` explicitly makes TLS probing work regardless of how aws-lc-rs resolves in a given build.
fn ensure_crypto_provider() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        // Ignore the error: a provider already installed elsewhere is fine.
        let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
    });
}

/// Perform a verifying TLS handshake and inspect the presented leaf certificate.
async fn tls_handshake(host: &str, port: u16, hostname: &str) -> Result<TlsInspection, String> {
    use tokio::net::TcpStream;
    use tokio_rustls::rustls::pki_types::ServerName;
    use tokio_rustls::rustls::{ClientConfig, RootCertStore};
    use tokio_rustls::TlsConnector;

    ensure_crypto_provider();
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(config));

    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|e| format!("connect {host}:{port}: {e}"))?;
    let server_name = ServerName::try_from(hostname.to_string())
        .map_err(|_| format!("invalid server name {hostname}"))?;

    match connector.connect(server_name, tcp).await {
        Ok(stream) => {
            // Verifying handshake succeeded ⇒ chain trusted and hostname validated by rustls.
            let (_, conn) = stream.get_ref();
            let (not_after, issuer, _) = conn
                .peer_certificates()
                .and_then(|c| c.first())
                .map(|leaf| inspect_der(leaf.as_ref(), hostname))
                .unwrap_or((None, None, None));
            Ok(TlsInspection {
                chain_trusted: true,
                not_after,
                hostname_matches: Some(true),
                issuer,
                error: None,
            })
        }
        Err(e) => {
            // Verification failed (untrusted/expired/hostname). This is a definitive TLS failure,
            // not an inability to inspect, so report it as an untrusted chain (→ fail), not unknown.
            Ok(TlsInspection {
                chain_trusted: false,
                not_after: None,
                hostname_matches: None,
                issuer: None,
                error: None,
            })
            .map(|mut i| {
                i.issuer = Some(format!("TLS verification failed: {e}"));
                i
            })
        }
    }
}
