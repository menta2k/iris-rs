//! Real mailboxes of the GreenMail test server. Start it with
//! `tests/integrations/up.sh`; without it these tests are skipped.

use std::time::Duration;

use iris_core::ErrorKind;
use iris_monitoring::{MailboxCredentials, MailboxFetcher, Placement, ProtocolFetcher};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use tokio::net::{TcpListener, TcpStream};

const USER: &str = "probe@example.test";
const PASSWORD: &str = "probe-pass";
const CA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/integrations/certs/ca.pem"
);

async fn fetcher() -> Option<ProtocolFetcher> {
    let running = TcpStream::connect("127.0.0.1:53993").await.is_ok();
    let Some(ca) = std::fs::read(CA).ok().filter(|_| running) else {
        eprintln!("skipping: GreenMail not reachable (run tests/integrations/up.sh)");
        return None;
    };
    Some(ProtocolFetcher::new(Some(&ca)).unwrap())
}

fn mailbox(protocol: &str) -> MailboxCredentials {
    MailboxCredentials {
        protocol: protocol.into(),
        host: "localhost".into(),
        port: if protocol == "imap" { 53993 } else { 53995 },
        username: USER.into(),
        password: PASSWORD.into(),
    }
}

fn token(name: &str) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    format!("iris-{name}-{}", now.unwrap().as_nanos())
}

/// Deliver a message with the token in its subject to INBOX.
async fn deliver(token: &str) {
    let message = Message::builder()
        .from("news@example.com".parse().unwrap())
        .to(USER.parse().unwrap())
        .subject(format!("hello [{token}]"))
        .body("first\n.dot\n".to_string())
        .unwrap();
    AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
        .port(53025)
        .build()
        .send(message)
        .await
        .unwrap();
}

/// Put such a message into the spam folder.
async fn file_as_spam(token: &str) {
    let stream = TcpStream::connect("127.0.0.1:53143").await.unwrap();
    let mut client = async_imap::Client::new(stream);
    client.read_response().await.unwrap().unwrap();
    let mut session = client.login(USER, PASSWORD).await.unwrap();
    let _ = session.create("Junk").await; // may exist
    let message = format!("Subject: hello [{token}]\r\n\r\nspam\r\n");
    session
        .append("Junk", None, None, message.as_bytes())
        .await
        .unwrap();
    session.logout().await.unwrap();
}

#[tokio::test]
async fn imap_tells_inbox_from_spam() {
    let Some(fetcher) = fetcher().await else {
        return;
    };
    let tokens = [token("inbox"), token("spam"), token("missing")];
    deliver(&tokens[0]).await;
    file_as_spam(&tokens[1]).await;

    let found = fetcher.find(&mailbox("imap"), &tokens).await.unwrap();
    let placements: Vec<_> = found
        .iter()
        .map(|f| (f.token.as_str(), f.placement))
        .collect();
    assert_eq!(
        placements,
        [
            (tokens[0].as_str(), Placement::Inbox),
            (tokens[1].as_str(), Placement::Spam),
        ],
        "the missing one is not listed"
    );
    assert!(found[0].raw.contains("first"));
}

#[tokio::test]
async fn pop3_cannot_tell_where_it_arrived() {
    let Some(fetcher) = fetcher().await else {
        return;
    };
    let tokens = [token("pop"), token("missing")];
    deliver(&tokens[0]).await;
    let found = fetcher.find(&mailbox("pop3"), &tokens).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].placement, Placement::Unknown);
    assert!(found[0].raw.contains("\n.dot"), "{}", found[0].raw);
}

#[tokio::test]
async fn verify_says_what_is_wrong() {
    let Some(fetcher) = fetcher().await else {
        return;
    };
    for protocol in ["imap", "pop3"] {
        fetcher.verify(&mailbox(protocol)).await.unwrap();

        let mut wrong = mailbox(protocol);
        wrong.password = "secret-typo".into();
        let error = fetcher.verify(&wrong).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Upstream);
        let text = error.message;
        assert!(text.contains("refused the user name or password"), "{text}");
        assert!(!text.contains("secret-typo"), "{text}");

        let mut closed = mailbox(protocol);
        closed.port = 1;
        let error = fetcher.verify(&closed).await.unwrap_err();
        assert!(error.message.contains("cannot connect"), "{error}");
    }
    let untrusting = ProtocolFetcher::new(None).unwrap();
    let error = untrusting.verify(&mailbox("imap")).await.unwrap_err();
    assert!(error.message.contains("no secure connection"), "{error}");

    let error = fetcher.verify(&mailbox("exchange")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Validation);
}

#[tokio::test]
async fn a_silent_server_is_given_up_on() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut account = mailbox("imap");
    account.port = silent.local_addr().unwrap().port();
    let fetcher = ProtocolFetcher::new(None)
        .unwrap()
        .with_timeout(Duration::from_millis(200));
    let error = fetcher.verify(&account).await.unwrap_err();
    assert!(error.message.contains("did not answer"), "{error}");
}

#[test]
fn a_file_without_certificates_is_an_error() {
    assert!(ProtocolFetcher::new(Some(b"nothing")).is_err());
}
