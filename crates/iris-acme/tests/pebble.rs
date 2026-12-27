//! Certificates from Pebble, the test authority of Let's Encrypt. Start it with
//! `tests/integrations/up.sh`; without it these tests are skipped.

use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use iris_acme::{
    describe, AcmeClient, CertificateAuthority, Cloudflare, DnsProvider, Propagation, TxtRecord,
};
use iris_core::{DomainError, DomainResult};
use tokio::net::TcpStream;

const DIRECTORY: &str = "https://localhost:54000/dir";
const CLOUDFLARE: &str = "http://127.0.0.1:54080/client/v4";
const DNS: &str = "127.0.0.1:58053";
const CA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/integrations/certs/ca.pem"
);

fn propagation(timeout: Duration) -> Propagation {
    Propagation {
        servers: vec![DNS.parse::<SocketAddr>().unwrap()],
        timeout,
        interval: Duration::from_millis(200),
    }
}

async fn client(timeout: Duration) -> Option<AcmeClient> {
    let running = TcpStream::connect("127.0.0.1:54000").await.is_ok();
    let Some(ca) = std::fs::read(CA).ok().filter(|_| running) else {
        eprintln!("skipping: Pebble not reachable (run tests/integrations/up.sh)");
        return None;
    };
    Some(AcmeClient::new(Some(&ca), propagation(timeout)).unwrap())
}

fn cloudflare() -> Cloudflare {
    Cloudflare::new(CLOUDFLARE, "test-token").unwrap()
}

/// Counts records, and can break them.
struct Spy {
    inner: Cloudflare,
    corrupt: bool,
    forget: bool,
    open: Mutex<i32>,
}

impl Spy {
    fn new(corrupt: bool, forget: bool) -> Self {
        Self {
            inner: cloudflare(),
            corrupt,
            forget,
            open: Mutex::new(0),
        }
    }
}

#[async_trait]
impl DnsProvider for Spy {
    async fn set_txt(&self, name: &str, value: &str) -> DomainResult<TxtRecord> {
        *self.open.lock().unwrap() += 1;
        if self.forget {
            return Ok(TxtRecord {
                zone_id: "zone-1".into(),
                zone: "example.test".into(),
                record_id: "none".into(),
            });
        }
        self.inner.set_txt(name, value).await
    }
    async fn remove_txt(&self, record: &TxtRecord) -> DomainResult<()> {
        *self.open.lock().unwrap() -= 1;
        if self.corrupt {
            return Err(DomainError::upstream("cannot remove"));
        }
        self.inner.remove_txt(record).await
    }
}

#[tokio::test]
async fn issues_and_renews_also_after_a_restart() {
    let Some(first) = client(Duration::from_secs(20)).await else {
        return;
    };
    let credentials = first.register("ops@example.test", DIRECTORY).await.unwrap();
    let dns = Spy::new(false, false);
    let old = first
        .issue(&credentials, "mx1.example.test", &dns)
        .await
        .unwrap();
    assert!(
        old.cert_pem.matches("BEGIN CERTIFICATE").count() >= 2,
        "full chain"
    );
    assert!(old.key_pem.contains("PRIVATE KEY"));
    assert!(old.expires_at > chrono::Utc::now());
    assert_eq!(
        describe(&old.cert_pem).unwrap().fingerprint,
        old.fingerprint
    );
    assert_eq!(*dns.open.lock().unwrap(), 0, "the record is removed");

    // Another process has only the stored credentials.
    let second = client(Duration::from_secs(20)).await.unwrap();
    let dns = Spy::new(true, false); // failing to clean up is no reason to fail
    let new = second
        .issue(&credentials, "mx1.example.test", &dns)
        .await
        .unwrap();
    assert_ne!(old.fingerprint, new.fingerprint);
    assert!(!format!("{new:?}").contains("PRIVATE"));
}

#[tokio::test]
async fn gives_up_if_the_record_does_not_appear() {
    let Some(client) = client(Duration::from_secs(1)).await else {
        return;
    };
    let credentials = client
        .register("ops@example.test", DIRECTORY)
        .await
        .unwrap();
    let dns = Spy::new(false, true);
    let e = client
        .issue(&credentials, "mx2.example.test", &dns)
        .await
        .unwrap_err();
    assert!(e.message.contains("was not visible after 1 seconds"), "{e}");
    assert_eq!(*dns.open.lock().unwrap(), 0, "the record is removed");
}

#[tokio::test]
async fn passes_on_what_the_authority_says() {
    let Some(client) = client(Duration::from_secs(5)).await else {
        return;
    };
    let e = client
        .register("not an address", DIRECTORY)
        .await
        .unwrap_err();
    assert!(e.message.starts_with("certificate authority:"), "{e}");
    let credentials = client
        .register("ops@example.test", DIRECTORY)
        .await
        .unwrap();
    let e = client
        .issue(&credentials, "blocked-domain.example", &cloudflare())
        .await
        .unwrap_err();
    assert!(
        e.message.contains("policy") || e.message.contains("blocked"),
        "{e}"
    );
}

/// A name server that answers every question with the record it was given.
async fn agreeable_dns(value: std::sync::Arc<Mutex<String>>) -> SocketAddr {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let address = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut query = [0u8; 512];
        while let Ok((_, from)) = socket.recv_from(&mut query).await {
            let name = query[12..].iter().position(|b| *b == 0).unwrap();
            let question = &query[12..12 + name + 5];
            let text = value.lock().unwrap().clone();
            let length = u8::try_from(text.len()).unwrap();
            let mut reply = vec![query[0], query[1], 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0];
            reply.extend_from_slice(question);
            reply.extend_from_slice(&[0xc0, 12, 0, 16, 0, 1, 0, 0, 0, 0, 0, length + 1, length]);
            reply.extend_from_slice(text.as_bytes());
            socket.send_to(&reply, from).await.unwrap();
        }
    });
    address
}

/// Tells only the agreeable name server about the record.
struct Hidden(std::sync::Arc<Mutex<String>>);

#[async_trait]
impl DnsProvider for Hidden {
    async fn set_txt(&self, _: &str, value: &str) -> DomainResult<TxtRecord> {
        *self.0.lock().unwrap() = value.to_string();
        Spy::new(false, true).set_txt("", "").await
    }
    async fn remove_txt(&self, _: &TxtRecord) -> DomainResult<()> {
        Ok(())
    }
}

#[tokio::test]
async fn says_why_the_authority_did_not_accept_the_validation() {
    if client(Duration::from_secs(5)).await.is_none() {
        return;
    }
    let value = std::sync::Arc::new(Mutex::new(String::new()));
    let propagation = Propagation {
        servers: vec![agreeable_dns(value.clone()).await],
        ..propagation(Duration::from_secs(5))
    };
    let client = AcmeClient::new(Some(&std::fs::read(CA).unwrap()), propagation).unwrap();
    let credentials = client
        .register("ops@example.test", DIRECTORY)
        .await
        .unwrap();
    let dns = Hidden(value);
    let issue = client.issue(&credentials, "mx3.example.test", &dns);
    let e = issue.await.unwrap_err();
    assert!(e.message.contains("TXT"), "{e}");
}
