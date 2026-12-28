//! Queue control against a stand-in for KumoMTA's administration interface. The bodies
//! and answers are those of kumod 2026.12.14.

use std::sync::{Arc, Mutex};

use iris_mta::{Hook, LiveKumoMta, MtaAdapter, MtaCommand};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

type Requests = Arc<Mutex<Vec<String>>>;

const SUSPENSIONS: &str = r#"[
 {"id":"k1","campaign":null,"tenant":"bulk","domain":"x.test","reason":"by hand","duration":"4m 59s"},
 {"id":"k2","campaign":null,"tenant":null,"domain":"y.test","reason":"wide","duration":"4m 59s"},
 {"id":"k3","campaign":null,"tenant":null,"domain":"x.test",
  "reason":"iris:00000000-0000-0000-0000-000000000007:x.test","duration":"9years"}]"#;

/// Answers every request and records its first line and body.
async fn admin(status: &'static str) -> (LiveKumoMta, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let requests = Requests::default();
    let seen = requests.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let mut text = String::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = sock.read(&mut buf).await.unwrap_or(0);
                text.push_str(&String::from_utf8_lossy(&buf[..n]));
                let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let length = head.to_lowercase();
                let length = length
                    .split_once("content-length: ")
                    .and_then(|(_, rest)| rest.lines().next()?.trim().parse::<usize>().ok());
                if n == 0 || body.len() >= length.unwrap_or(0) {
                    break;
                }
            }
            let line = text.lines().next().unwrap_or("").replace(" HTTP/1.1", "");
            let body = text.split_once("\r\n\r\n").map_or("", |(_, b)| b);
            seen.lock().unwrap().push(format!("{line} {body}"));
            let answer = if line.starts_with("GET /api/admin/suspend") {
                SUSPENSIONS
            } else {
                "{}"
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            let _ = sock.write_all(reply.as_bytes()).await;
        }
    });
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);
    (mta, requests)
}

fn taken(requests: &Requests) -> Vec<String> {
    std::mem::take(&mut requests.lock().unwrap())
}

#[tokio::test]
async fn actions_send_exact_requests() {
    let (mta, requests) = admin("200 OK").await;
    for command in [
        MtaCommand::SuspendQueue {
            queue: "bulk@x.test".into(),
            id: Uuid::from_u128(7),
            secs: Some(60),
        },
        MtaCommand::BounceQueue("x.test".into()),
        MtaCommand::RetryQueue("bulk@x.test".into()),
        MtaCommand::CancelSuspension("k3".into()),
    ] {
        mta.execute(command).await.unwrap();
    }
    assert_eq!(
        taken(&requests),
        [
            r#"POST /api/admin/suspend/v1 {"queue_names":["bulk@x.test"],"tenant":"bulk","domain":"x.test","reason":"iris:00000000-0000-0000-0000-000000000007:bulk@x.test","duration":"60s"}"#,
            r#"POST /api/admin/bounce/v1 {"queue_names":["x.test"],"domain":"x.test","reason":"bounced in Iris","duration":"1s"}"#,
            r#"POST /api/admin/rebind/v1 {"tenant":"bulk","domain":"x.test","reason":"retried in Iris","always_flush":true,"data":{}}"#,
            r#"DELETE /api/admin/suspend/v1 {"id":"k3"}"#,
        ]
    );
}

#[tokio::test]
async fn resume_cancels_what_was_made_for_the_queue() {
    let (mta, requests) = admin("200 OK").await;
    let resume = |queue: &str| mta.execute(MtaCommand::ResumeQueue(queue.into()));
    assert_eq!(resume("bulk@x.test").await.unwrap(), "resumed");
    assert_eq!(
        taken(&requests)[1],
        r#"DELETE /api/admin/suspend/v1 {"id":"k1"}"#
    );
    assert_eq!(resume("x.test").await.unwrap(), "resumed");
    assert_eq!(
        taken(&requests)[1],
        r#"DELETE /api/admin/suspend/v1 {"id":"k3"}"#
    );
    // Made elsewhere for the domain, so it holds the queues of all pools.
    let held = resume("y.test").await.unwrap_err();
    assert!(held.message.contains("suspend-cancel --id k2"), "{held}");
    assert_eq!(taken(&requests).len(), 1);
    assert!(resume("bulk@x.test!mx").await.is_err());
    assert_eq!(taken(&requests).len(), 1);
    assert_eq!(resume("z.test").await.unwrap(), "is not suspended");
    assert_eq!(taken(&requests).len(), 1);
    assert!(resume("bulk@y.test").await.is_err());
    assert_eq!(taken(&requests).len(), 1, "a wider one is left alone");
}

#[tokio::test]
async fn what_means_every_queue_is_never_sent() {
    let (mta, requests) = admin("200 OK").await;
    for command in [
        MtaCommand::BounceQueue(String::new()),
        MtaCommand::BounceQueue("@".into()),
        MtaCommand::RetryQueue("@!mx".into()),
        MtaCommand::SuspendQueue {
            queue: "@".into(),
            id: Uuid::nil(),
            secs: None,
        },
    ] {
        let e = mta.execute(command).await.unwrap_err();
        assert!(e.to_string().contains("all mail"), "{e}");
    }
    assert!(taken(&requests).is_empty());
}

#[tokio::test]
async fn failures_and_missing_queues_are_told_apart() {
    let (mta, _) = admin("500 Oops").await;
    let e = mta.execute(MtaCommand::BounceQueue("x.test".into())).await;
    assert!(e.unwrap_err().to_string().contains("HTTP 500"));
    let (mta, requests) = admin("404 Not Found").await;
    assert_eq!(mta.inspect_queue("a b@x.test", 9).await.unwrap(), None);
    let want = "GET /api/admin/inspect-sched-q/v1?queue_name=a%20b%40x.test&limit=9 ";
    assert_eq!(taken(&requests), [want]);
    // Over already.
    let gone = mta.execute(MtaCommand::CancelSuspension("k".into())).await;
    assert!(gone.is_ok());
}

/// Nobody has to set up a hook for something that KumoMTA does itself.
#[tokio::test]
async fn a_reload_without_a_hook_asks_kumomta() {
    let (mta, requests) = admin("200 OK").await;
    let told = mta.execute(MtaCommand::ReloadService).await.unwrap();
    assert!(told.contains("KumoMTA"), "{told}");
    assert_eq!(taken(&requests), ["POST /api/admin/bump-config-epoch "]);

    let (mta, _) = admin("500 Internal Server Error").await;
    let failed = mta.execute(MtaCommand::ReloadService).await.unwrap_err();
    assert!(failed.message.contains("HTTP 500"), "{failed}");
}
