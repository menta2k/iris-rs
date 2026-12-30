//! SMTP submission against a scripted server (spec 010 US1, research D1).

use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use iris_core::entity::Listener;
use iris_core::ErrorKind;
use iris_mta::{
    choose_listener, sender_from_header, Destination, SmtpSubmitter, Stage, Submission, Submitter,
    Target, Times,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// Answers by recipient address, so that each test reads as its own script.
#[derive(Default)]
struct Server {
    connections: AtomicUsize,
    messages: Mutex<Vec<String>>,
    commands: Mutex<Vec<String>>,
}

impl Server {
    async fn start() -> (Arc<Self>, Target) {
        let server = Arc::new(Self::default());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shared = server.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                shared.connections.fetch_add(1, SeqCst);
                let shared = shared.clone();
                tokio::spawn(async move { shared.serve(socket).await });
            }
        });
        let target = Target {
            host: "127.0.0.1".into(),
            port: addr.port(),
            encrypt: false,
            authenticate: false,
            verify_certificate: false,
        };
        (server, target)
    }

    async fn serve(&self, socket: tokio::net::TcpStream) -> Option<()> {
        let mut io = BufReader::new(socket);
        io.write_all(b"220 test ESMTP\r\n").await.ok()?;
        let mut recipients = String::new();
        loop {
            let mut line = String::new();
            if io.read_line(&mut line).await.ok()? == 0 {
                return None;
            }
            let line = line.trim_end().to_string();
            self.commands.lock().unwrap().push(line.clone());
            let reply = match line.split([' ', ':']).next()? {
                "EHLO" => "250-test\r\n250-AUTH PLAIN\r\n250 8BITMIME",
                "AUTH" if line.ends_with("AHVzZXIAcGFzcw==") => "235 ok",
                "AUTH" => "535 5.7.8 wrong",
                "MAIL" if line.contains("blocked@") => "550 5.7.1 sender refused",
                "MAIL" => {
                    recipients.clear();
                    "250 ok"
                }
                "RCPT" if line.contains("gone@") => "550 5.1.1 no such user",
                "RCPT" if line.contains("busy@") => "451 4.3.0 try later",
                "RCPT" if line.contains("hangup@") => return None,
                "RCPT" => {
                    recipients.push_str(&line);
                    "250 ok"
                }
                "DATA" => {
                    io.write_all(b"354 go\r\n").await.ok()?;
                    let mut message = String::new();
                    while !message.ends_with("\r\n.\r\n") {
                        if io.read_line(&mut message).await.ok()? == 0 {
                            return None;
                        }
                    }
                    if recipients.contains("slow@") {
                        std::future::pending::<()>().await;
                    }
                    let content = recipients.contains("content@");
                    let later = recipients.contains("lost-later@");
                    if recipients.contains("lost@") || later && !content {
                        return None;
                    }
                    if content {
                        "554 5.7.1 content refused"
                    } else if recipients.contains("trouble@") {
                        "421 4.3.0 technical difficulties"
                    } else if recipients.contains("full@") {
                        "452 4.3.1 spool full"
                    } else {
                        self.messages.lock().unwrap().push(message);
                        if recipients.contains("once@") {
                            io.write_all(b"250 queued\r\n").await.ok()?;
                            return None;
                        }
                        "250 queued"
                    }
                }
                _ => "250 ok",
            };
            io.write_all(format!("{reply}\r\n").as_bytes()).await.ok()?;
        }
    }
}

fn mail(recipients: &[&str]) -> Submission {
    Submission {
        sender: "news@example.com".into(),
        recipients: recipients.iter().map(ToString::to_string).collect(),
        message: "Subject: hi\n\n.dot\nbye".into(),
        credentials: None,
    }
}

async fn setup() -> (Arc<Server>, SmtpSubmitter) {
    let (server, target) = Server::start().await;
    (server, SmtpSubmitter::new(Destination::Fixed(target)))
}

#[tokio::test]
async fn accepted_after_the_final_reply_and_the_connection_is_reused() {
    let (server, submitter) = setup().await;
    for _ in 0..3 {
        let receipt = submitter
            .submit(&mail(&["a@x.com", "b@x.com"]))
            .await
            .unwrap();
        assert_eq!(receipt.accepted, 2);
        assert!(receipt.rejected.is_empty() && !receipt.simulated);
    }
    assert_eq!(server.connections.load(SeqCst), 1);
    let messages = server.messages.lock().unwrap();
    assert_eq!(messages[0], "Subject: hi\r\n\r\n..dot\r\nbye\r\n.\r\n");
}

#[tokio::test]
async fn each_rejected_recipient_is_named() {
    let (_, submitter) = setup().await;
    let receipt = submitter
        .submit(&mail(&["a@x.com", "gone@x.com", "busy@x.com"]))
        .await
        .unwrap();
    assert_eq!(receipt.accepted, 1);
    let rejected: Vec<_> = receipt
        .rejected
        .iter()
        .map(|r| (r.address.as_str(), r.reason.as_str(), r.permanent))
        .collect();
    assert_eq!(
        rejected,
        [
            ("gone@x.com", "550 5.1.1 no such user", true),
            ("busy@x.com", "451 4.3.0 try later", false),
        ]
    );
}

/// KumoMTA refuses the whole message if one recipient is suppressed.
#[tokio::test]
async fn a_refusal_of_the_message_is_narrowed_down_to_its_recipients() {
    let (server, submitter) = setup().await;
    let receipt = submitter
        .submit(&mail(&["a@x.com", "content@x.com", "b@x.com", "c@x.com"]))
        .await
        .unwrap();
    assert_eq!(receipt.accepted, 3);
    assert_eq!(receipt.rejected.len(), 1);
    assert_eq!(receipt.rejected[0].address, "content@x.com");
    assert_eq!(server.connections.load(SeqCst), 1);

    let receipt = submitter
        .submit(&mail(&["full@x.com", "a@x.com"]))
        .await
        .unwrap();
    assert_eq!(receipt.rejected.len(), 2, "temporary: not tried again");
}

#[tokio::test]
async fn an_interruption_after_some_were_accepted_is_reported_for_the_rest() {
    let (_, submitter) = setup().await;
    let receipt = submitter
        .submit(&mail(&[
            "a@x.com",
            "b@x.com",
            "content@x.com",
            "lost-later@x.com",
        ]))
        .await
        .unwrap();
    assert_eq!(receipt.accepted, 2);
    assert_eq!(receipt.rejected.len(), 2);
    assert!(receipt.rejected.iter().any(|r| !r.permanent));
    assert!(receipt.uncertain, "it broke after the message was sent");
}

#[tokio::test]
async fn nothing_accepted() {
    let (server, submitter) = setup().await;
    // (recipient, permanent)
    for (to, permanent) in [
        ("gone@x.com", true),
        ("busy@x.com", false),
        ("content@x.com", true),
        ("full@x.com", false),
    ] {
        let receipt = submitter.submit(&mail(&[to])).await.unwrap();
        assert_eq!(receipt.accepted, 0, "{to}");
        assert_eq!(receipt.rejected[0].permanent, permanent, "{to}");
    }
    let refused = Submission {
        sender: "blocked@example.com".into(),
        ..mail(&["a@x.com"])
    };
    let receipt = submitter.submit(&refused).await.unwrap();
    assert!(receipt.rejected[0].reason.contains("sender refused"));
    assert!(server.messages.lock().unwrap().is_empty());
    assert_eq!(server.connections.load(SeqCst), 1, "still usable");
}

#[tokio::test]
async fn a_lost_connection_is_not_a_success() {
    let (server, submitter) = setup().await;
    for to in ["hangup@x.com", "lost@x.com"] {
        let error = submitter.submit(&mail(&[to])).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Dependency, "{to}");
    }
    assert!(server.messages.lock().unwrap().is_empty());

    let (_, mut target) = Server::start().await;
    target.port = 1;
    let nobody = SmtpSubmitter::new(Destination::Fixed(target));
    let error = nobody.submit(&mail(&["a@x.com"])).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Dependency);
}

fn within(start_ms: u64, finish_ms: u64) -> Times {
    let from_now = |ms| tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
    Times {
        start_by: from_now(start_ms),
        finish_by: from_now(finish_ms),
    }
}

#[tokio::test]
async fn a_failure_tells_whether_the_message_may_have_been_taken() {
    let (_, submitter) = setup().await;
    for (to, stage) in [
        ("not an address", Stage::NotTaken),
        ("hangup@x.com", Stage::NotTaken),
        ("lost@x.com", Stage::Unknown),
        ("trouble@x.com", Stage::NotTaken),
        ("slow@x.com", Stage::Unknown),
    ] {
        let message = mail(&[to]);
        let done = submitter.submit_within(&message, within(500, 500)).await;
        assert_eq!(done.unwrap_err().stage, stage, "{to}");
    }
    // A refusal is an answer, and the connection is good for the next one.
    let message = mail(&["content@x.com"]);
    let done = submitter.submit_within(&message, within(500, 500)).await;
    assert_eq!(done.unwrap().rejected.len(), 1);
}

#[tokio::test]
async fn waiting_for_a_free_connection_ends_in_time() {
    let (server, submitter) = setup().await;
    let submitter = Arc::new(submitter);
    for _ in 0..64 {
        let submitter = submitter.clone();
        tokio::spawn(async move {
            let _ = submitter
                .submit_within(&mail(&["slow@x.com"]), within(5_000, 5_000))
                .await;
        });
    }
    while server.connections.load(SeqCst) < 64 {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let message = mail(&["a@x.com"]);
    let done = submitter.submit_within(&message, within(50, 5_000)).await;
    assert_eq!(done.unwrap_err().stage, Stage::Waiting);
}

#[tokio::test]
async fn a_connection_that_closed_while_idle_is_replaced() {
    let (server, submitter) = setup().await;
    submitter.submit(&mail(&["once@x.com"])).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    submitter.submit(&mail(&["a@x.com"])).await.unwrap();
    assert_eq!(server.messages.lock().unwrap().len(), 2, "each sent once");
}

#[tokio::test]
async fn authentication() {
    let (server, mut target) = Server::start().await;
    target.authenticate = true;
    let submitter = SmtpSubmitter::new(Destination::Fixed(target));
    let with = |password: &str| Submission {
        credentials: Some(("user".into(), password.into())),
        ..mail(&["a@x.com"])
    };
    submitter.submit(&with("pass")).await.unwrap();
    let error = submitter.submit(&with("other")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Dependency);
    assert!(!error.message.contains("other"));
    assert_eq!(server.messages.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn addresses_cannot_inject_commands() {
    let (server, submitter) = setup().await;
    for bad in ["a@x.com>\r\nRCPT TO:<b@x.com", "nonsense", ""] {
        let error = submitter.submit(&mail(&[bad])).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Validation, "{bad:?}");
    }
    assert_eq!(server.connections.load(SeqCst), 0);
}

fn listener(name: &str, node: Option<&str>, port: i32) -> Listener {
    Listener {
        id: uuid::Uuid::new_v4(),
        name: name.into(),
        kind: "submission".into(),
        bind: "0.0.0.0".into(),
        port,
        hostname: String::new(),
        relay_allowlist: vec![],
        tls_enabled: false,
        tls_cert_path: String::new(),
        tls_key_path: String::new(),
        require_auth: false,
        max_message_size: 0,
        allowed_from_domains: vec![],
        node_id: node.map(Into::into),
        enabled: true,
    }
}

#[test]
fn the_listener_of_this_node_is_chosen() {
    let mut all = vec![
        listener("b", None, 2),
        listener("a", None, 1),
        listener("z", Some("n1"), 3),
        listener("y", Some("n2"), 4),
    ];
    let port = |all: &[Listener], node| choose_listener(all, node).map(|t| t.port);
    assert_eq!(port(&all, Some("n1")), Some(3), "its own first");
    assert_eq!(port(&all, Some("n3")), Some(1), "then by name");
    assert_eq!(port(&all, None), Some(1), "single node");
    all[0].require_auth = true;
    assert_eq!(port(&all, Some("n1")), Some(2), "one with a password first");
    all[2].port = 2;
    let target = choose_listener(&all, Some("n1")).unwrap();
    assert!(
        !target.authenticate,
        "its own replaces the one on the same port"
    );
    all.retain(|l| l.name == "a");
    all[0].require_auth = true;
    let target = choose_listener(&all, None).unwrap();
    assert_eq!(target.host, "127.0.0.1", "a wildcard is reached locally");
    assert!(target.authenticate && target.encrypt && !target.verify_certificate);
    all[0].enabled = false;
    assert!(choose_listener(&all, None).is_none());
    all[0].enabled = true;
    all[0].kind = "inbound-mx".into();
    assert!(choose_listener(&all, None).is_none());
}

#[test]
fn the_sender_comes_from_the_from_header() {
    let from = |m: &str| sender_from_header(m);
    assert_eq!(
        from("To: x@y.z\r\nFROM: A <a@b.c>\r\n\r\n").as_deref(),
        Some("a@b.c")
    );
    assert_eq!(
        from("From: \"A, B\"\n <a@b.c>\n\nhi").as_deref(),
        Some("a@b.c")
    );
    assert_eq!(from("From: a@b.c\n\n").as_deref(), Some("a@b.c"));
    assert_eq!(
        from("Subject: x\n\nFrom: a@b.c\n"),
        None,
        "that is the body"
    );
    assert_eq!(from("From: nobody\n\n"), None);
}

#[tokio::test]
async fn a_remote_server_must_offer_encryption() {
    let (server, mut target) = Server::start().await;
    target.encrypt = true;
    target.verify_certificate = true;
    let submitter = SmtpSubmitter::new(Destination::Fixed(target));
    let refused = submitter.submit(&mail(&["a@x.com"])).await.unwrap_err();
    assert!(refused.message.contains("encryption"), "{refused}");
    assert!(server.messages.lock().unwrap().is_empty());
}
