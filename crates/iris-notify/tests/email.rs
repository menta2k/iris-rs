//! Email against small SMTP servers, and GreenMail for TLS if it is running
//! (`tests/integrations/up.sh`).

use std::time::Duration;

use iris_core::{Destination, ErrorKind, Notification, Notifier};
use iris_notify::LiveNotifier;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const CA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/integrations/certs/ca.pem"
);

/// Accepts one message, and gives `verdict` on its recipient.
async fn mail_server(verdict: &'static str) -> (u16, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let session = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let (mut all, mut data) = (String::new(), false);
        stream.write_all(b"220 hi\r\n").await.unwrap();
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
                return all;
            }
            all.push_str(&line);
            let reply = match (data, line.trim_end()) {
                (true, ".") => {
                    data = false;
                    "250 queued as 42"
                }
                (true, _) => continue,
                (_, "DATA") => {
                    data = true;
                    "354 go"
                }
                (_, l) if l.starts_with("RCPT") => verdict,
                _ => "250 ok",
            };
            let _ = stream.write_all(format!("{reply}\r\n").as_bytes()).await;
        }
    });
    (port, session)
}

fn to(config: Value) -> Destination {
    Destination {
        kind: "email".into(),
        target: "probe@example.test".into(),
        config,
        secret: Some("probe-pass".into()),
    }
}

fn plain(port: u16) -> Value {
    json!({ "smtp_host": "127.0.0.1", "smtp_port": port, "security": "none", "from": "iris@example.com" })
}

fn test() -> Notification {
    Notification {
        event: "test".into(),
        subject: "Hello\r\nBcc: x@example.org".into(),
        text: "It works".into(),
        ..Notification::default()
    }
}

fn quick() -> LiveNotifier {
    LiveNotifier {
        timeout: Duration::from_millis(500),
        ..LiveNotifier::default()
    }
}

#[tokio::test]
async fn returns_what_the_server_says() {
    let (port, session) = mail_server("250 ok").await;
    let answer = quick().send(&to(plain(port)), &test()).await.unwrap();
    assert_eq!(answer, "250 queued as 42");
    let sent = session.await.unwrap();
    assert!(sent.contains("RCPT TO:<probe@example.test>"));
    assert!(!sent.contains("\r\nBcc:"), "{sent}");

    let (port, _session) = mail_server("550 no such user").await;
    let e = quick().send(&to(plain(port)), &test()).await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Upstream);
    assert!(e.message.contains("no such user"), "{e}");
}

#[tokio::test]
async fn link_local_addresses_are_refused() {
    let mut config = plain(25);
    config["smtp_host"] = json!("169.254.169.254");
    let e = quick().send(&to(config), &test()).await.unwrap_err();
    assert!(e.message.contains("link-local"), "{e}");
}

#[tokio::test]
async fn does_not_wait_for_ever() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    assert!(quick().send(&to(plain(port)), &test()).await.is_err());
}

#[tokio::test]
async fn a_password_is_never_sent_in_clear() {
    let mut config = plain(25);
    config["username"] = json!("probe");
    let e = quick().check(&to(config)).unwrap_err();
    assert!(e.message.contains("encrypted"), "{e}");

    // A server without STARTTLS is not used in clear instead.
    let (port, session) = mail_server("250 ok").await;
    let mut config = plain(port);
    config["security"] = json!("starttls");
    config["username"] = json!("probe");
    assert!(quick().send(&to(config), &test()).await.is_err());
    assert!(!session.await.unwrap().contains("AUTH"));
}

#[tokio::test]
async fn signs_in_over_tls() {
    let running = TcpStream::connect("127.0.0.1:53465").await.is_ok();
    let Some(ca) = std::fs::read(CA).ok().filter(|_| running) else {
        eprintln!("skipping: GreenMail not reachable (run tests/integrations/up.sh)");
        return;
    };
    let config = json!({ "smtp_host": "localhost", "smtp_port": 53465, "security": "tls",
        "username": "probe@example.test", "from": "iris@example.com" });
    let trusting = LiveNotifier {
        extra_ca: Some(ca),
        ..LiveNotifier::default()
    };
    let answer = trusting.send(&to(config.clone()), &test()).await.unwrap();
    assert!(answer.starts_with("250"), "{answer}");
    let e = LiveNotifier::default()
        .send(&to(config.clone()), &test())
        .await;
    assert!(e.is_err(), "unknown authority");
    let wrong = Destination {
        secret: Some("typo-pass".into()),
        ..to(config)
    };
    let e = trusting.send(&wrong, &test()).await.unwrap_err();
    assert!(!e.message.contains("typo-pass"), "{e}");
}

#[test]
fn unusable_settings_are_refused() {
    let mut unknown = plain(25);
    unknown["password"] = json!("in the wrong place");
    for config in [json!({}), unknown, plain(0)] {
        assert!(quick().check(&to(config)).is_err());
    }
    let target = Destination {
        target: "nobody".into(),
        ..to(plain(25))
    };
    assert!(quick().check(&target).is_err());
    let no_password =
        json!({ "smtp_host": "h", "smtp_port": 587, "username": "u", "from": "a@b.c" });
    assert!(quick()
        .check(&Destination {
            secret: None,
            ..to(no_password)
        })
        .is_err());
}
