//! GreenArrow's HTTP Submission API and the injection of the Go version (spec 035).

use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use iris_core::idempotence::{Claim, IdempotenceStore, Settlement, Ticket};
use iris_core::{DomainError, DomainResult};
use iris_mta::mime::header_of;
use iris_mta::{HandoverError, Receipt, Rejection, Stage, Submission, Submitter, Times};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::support::Harness;

const SEND: &str = "/api/v1/send.json";
const GO: &str = "/api/inject";

type Handover = Result<Receipt, HandoverError>;

/// Gives the prepared answers one after the other, then accepts everything.
#[derive(Default)]
struct FakeServer {
    answers: Mutex<VecDeque<Handover>>,
    submitted: Mutex<Vec<Submission>>,
    delay: Mutex<Duration>,
}

impl FakeServer {
    fn then(&self, answers: impl IntoIterator<Item = Handover>) {
        self.answers.lock().unwrap().extend(answers);
    }
    fn taken(&self) -> Vec<Submission> {
        std::mem::take(&mut self.submitted.lock().unwrap())
    }
}

#[async_trait::async_trait]
impl Submitter for FakeServer {
    async fn submit(&self, _: &Submission) -> DomainResult<Receipt> {
        unreachable!("always with a time limit")
    }
    async fn submit_within(&self, s: &Submission, _: Times) -> Handover {
        let delay = *self.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        self.submitted.lock().unwrap().push(s.clone());
        let next = self.answers.lock().unwrap().pop_front();
        next.unwrap_or_else(|| receipt(s.recipients.len(), &[]))
    }
}

fn receipt(accepted: usize, rejected: &[(&str, &str, bool)]) -> Handover {
    Ok(Receipt {
        uncertain: false,
        accepted,
        rejected: rejected
            .iter()
            .map(|(address, reason, permanent)| Rejection {
                address: (*address).into(),
                reason: (*reason).into(),
                permanent: *permanent,
            })
            .collect(),
        simulated: false,
    })
}

/// Who has it is not known for one recipient.
fn uncertain(accepted: usize) -> Handover {
    receipt(accepted, &[("busy@example.net", "no answer", false)]).map(|r| Receipt {
        uncertain: true,
        ..r
    })
}

fn broken(stage: Stage) -> Handover {
    Err(HandoverError {
        stage,
        error: DomainError::dependency("mail server down"),
    })
}

async fn setup() -> Option<(Harness, Arc<FakeServer>)> {
    let server = Arc::new(FakeServer::default());
    let submitter = server.clone();
    let h = Harness::setup_with(|s| s.submitter = submitter).await?;
    add_credential(&h).await;
    Some((h, server))
}

async fn add_credential(h: &Harness) {
    let t = h.owner_token().await;
    let credential =
        json!({ "name": "c", "username": "api", "password": "pw", "max_recipients": 5 });
    let uri = "/api/v1/injection-credentials";
    let (status, _) = h.request("POST", uri, Some(&t), Some(credential)).await;
    assert_eq!(status, 201);
}

/// The example of GreenArrow's documentation.
fn example() -> Value {
    json!({
        "html": "html content goes <b>here</b>",
        "text": "text content goes here",
        "subject": "this is the subject",
        "to": [{ "email": "john@example.net", "name": "John Doe" }],
        "from_email": "company@example.com",
        "from_name": "Your Company",
        "mailclass": "trans",
        "headers": { "X-foo": "bar" }
    })
}

fn with(changes: Value) -> Value {
    let mut all = example();
    for (name, value) in changes.as_object().unwrap() {
        all[name] = value.clone();
    }
    all
}

async fn send(h: &Harness, message: Value) -> Value {
    let body = json!({ "username": "api", "password": "pw", "message": message });
    let (status, reply) = h.request("POST", SEND, None, Some(body)).await;
    assert_eq!(status, 200);
    reply
}

async fn send_all(h: &Harness, messages: Vec<Value>, time: u64) -> Vec<Value> {
    let body = json!({ "username": "api", "password": "pw", "messages": messages,
        "max_request_time": time });
    let (_, reply) = h.request("POST", SEND, None, Some(body)).await;
    assert_eq!(reply["success"], 1, "{reply}");
    reply["messages"].as_array().unwrap().clone()
}

fn reason(reply: &Value) -> &str {
    let failed = reply["success"] == 0;
    assert_eq!(reply.get("error").is_some(), failed, "{reply}");
    reply["result_reason"].as_str().unwrap()
}

#[tokio::test]
async fn the_example_of_the_documentation() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let reply = send(&h, example()).await;
    let id = reply["message_id"].as_str().unwrap();
    let expected = json!({ "success": 1, "message_id": id, "result_reason": "success_immediate" });
    assert_eq!(reply, expected);

    let sent = &server.taken()[0];
    assert_eq!(sent.sender, "company@example.com");
    assert_eq!(sent.recipients, ["john@example.net"]);
    assert_eq!(sent.credentials, Some(("api".into(), "pw".into())));
    for (name, value) in [
        ("X-foo", "bar"),
        ("X-Mail-Class", "trans"),
        ("X-GreenArrow-MailClass", "trans"),
        ("Message-ID", &format!("<{id}>")),
    ] {
        assert_eq!(header_of(&sent.message, name).as_deref(), Some(value));
    }
}

/// The request of the Go version's own test.
#[tokio::test]
async fn a_client_of_the_go_version() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let body = json!({
        "username": "api", "password": "pw",
        "message": {
            "html": "<p>hello</p>", "text": "hello", "subject": "Your order",
            "to": [{ "email": "buyer@example.net", "name": "Buyer" }],
            "from_email": "news@acme.example.com", "from_name": "Example",
            "mailclass": "acme_k",
            "headers": [{ "X-Feedback-ID": "x:1:1:acme" }, { "X-Two": 2 }]
        }
    });
    // It did not ask for a content type.
    let raw = Value::String(body.to_string());
    let (status, reply) = h.request("POST", GO, None, Some(raw)).await;
    assert_eq!(
        (status.as_u16(), &reply["success"]),
        (200, &json!(1)),
        "{reply}"
    );
    let sent = server.taken().remove(0).message;
    assert_eq!(header_of(&sent, "X-Mail-Class").as_deref(), Some("acme_k"));
    assert_eq!(header_of(&sent, "X-Two").as_deref(), Some("2"));

    let mut wrong = body.clone();
    wrong["password"] = json!("no");
    let mut incomplete = body.clone();
    incomplete["message"]["subject"] = json!("");
    for (method, body, expected) in [
        ("POST", Some(wrong), 401),
        ("POST", Some(incomplete), 400),
        ("POST", Some(json!("{")), 400),
        ("GET", None, 405),
    ] {
        let (status, reply) = h.request(method, GO, None, body).await;
        assert_eq!(status, expected, "{reply}");
        assert_eq!(reply["success"], 0);
        assert!(!reply["error"].as_str().unwrap().is_empty());
    }
    server.then([broken(Stage::NotTaken)]);
    let (status, _) = h.request("POST", GO, None, Some(body)).await;
    assert_eq!(status, 502);
}

/// As a real server answered on 2026-12-30.
#[tokio::test]
async fn errors_of_the_request() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let ok = json!({ "username": "api", "password": "pw", "message": example() });
    let but = |name: &str, value: Value| {
        let mut all = ok.clone();
        all[name] = value;
        all.to_string()
    };
    let call = |method: &'static str, kind: &'static str, encoding: &'static str, body: String| {
        let request = Request::builder().method(method).uri(SEND);
        let request = request.header("content-type", kind);
        let request = request.header("content-encoding", encoding);
        let request = request.body(Body::from(body)).unwrap();
        let app = h.app.clone();
        async move {
            let reply = app.oneshot(request).await.unwrap();
            assert_eq!(reply.status(), 200);
            assert_eq!(reply.headers()["content-type"], "application/json");
            let bytes = axum::body::to_bytes(reply.into_body(), 1 << 20).await;
            serde_json::from_slice::<Value>(&bytes.unwrap()).unwrap()
        }
    };
    let json = "application/json";
    let bad = |text: &str| json!({ "success": 0, "error": text, "result_reason": "request_error" });
    let no_content_type = bad("requires content-type of application/json");
    assert_eq!(
        call("GET", "text/html", "", String::new()).await,
        no_content_type
    );
    assert_eq!(
        call("POST", "text/plain", "", ok.to_string()).await,
        no_content_type
    );
    let login = "incorrect username/password";
    for (encoding, body, text) in [
        (
            "",
            String::new(),
            "no data in POST or PUT payload, or maximum payload size exceeded",
        ),
        ("gzip", ok.to_string(), "unable to un-gzip data"),
        ("", "{\"username\":".into(), "unable to decode json"),
        ("", " [{}]".into(), "request must be a JSON object"),
        ("", "{\"message\":{}}".into(), "need key 'username'"),
        ("", "{\"username\":\"api\"}".into(), "need key 'password'"),
        ("", but("password", json!("x")), login),
        ("", but("username", json!("nobody")), login),
        (
            "",
            json!({ "username": "x", "password": "x" }).to_string(),
            login,
        ),
        (
            "",
            but("message", Value::Null),
            "need key 'message' or 'messages'",
        ),
        (
            "",
            but("messages", json!([])),
            "only one of 'message' and 'messages' may be given",
        ),
        (
            "",
            but("injection_method", json!("smtp")),
            "injection_method must be redis or qmqp",
        ),
        (
            "",
            but("max_request_time", json!(61)),
            "max_request_time must be an integer between 1 and 60",
        ),
    ] {
        assert_eq!(call("POST", json, encoding, body).await, bad(text));
    }
    for (messages, text) in [
        (json!([]), "'messages' must have 1 to 500 messages"),
        (
            json!(vec![0; 501]),
            "'messages' must have 1 to 500 messages",
        ),
        (json!({}), "'messages' must be an array"),
    ] {
        let body = json!({ "username": "api", "password": "pw", "messages": messages });
        assert_eq!(call("POST", json, "", body.to_string()).await, bad(text));
    }
    assert!(server.taken().is_empty());

    for method in ["GET", "DELETE", "PATCH"] {
        let reply = call(method, json, "", ok.to_string()).await;
        assert_eq!(reply, bad("use POST or PUT"));
    }
    let long = "a".repeat(1 << 20);
    let reply = call("POST", json, "", but("username", json!(long))).await;
    assert_eq!(reply, bad(login));
    assert!(server.taken().is_empty());

    let kind = "application/json; charset=utf-8";
    for body in [
        ok.to_string(),
        but("injection_method", json!("qmqp")),
        but("max_request_time", json!(60)),
        but("unknown", json!(1)),
    ] {
        assert_eq!(
            reason(&call("PUT", kind, "", body).await),
            "success_immediate"
        );
    }
}

#[tokio::test]
async fn errors_of_a_message() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let mime = "From: a@example.com\n\nhi";
    let many: serde_json::Map<_, _> = (0..101).map(|i| (format!("X-{i}"), json!(""))).collect();
    let crowd = json!(vec![json!({ "email": "a@example.net" }); 6]);
    let person = |more: Value| {
        let mut one = json!({ "email": "a@example.net" });
        for (name, value) in more.as_object().unwrap() {
            one[name] = value.clone();
        }
        json!([one])
    };
    for (message, word) in [
        (json!("text"), "object"),
        (with(json!({ "subject": null })), "subject"),
        (with(json!({ "subject": 1 })), "invalid message"),
        (with(json!({ "from_email": "" })), "from_email"),
        (with(json!({ "from_email": "nobody" })), "email address"),
        (with(json!({ "to": null })), "to is required"),
        (
            with(json!({ "to": [{ "name": "x" }] })),
            "email is required",
        ),
        (with(json!({ "bcc": ["x\r\ny@z"] })), "email address"),
        (with(json!({ "envelope_recipients": [] })), "recipient"),
        (
            with(json!({ "envelope_recipients": vec!["a@example.net"; 6] })),
            "too many",
        ),
        (with(json!({ "html": null, "text": "" })), "html or text"),
        (
            with(json!({ "individualize_messages": true })),
            "individualize_messages",
        ),
        (
            with(json!({ "message_variables": {} })),
            "individualize_messages",
        ),
        (
            with(json!({ "to": person(json!({ "variables": {} })) })),
            "individualize_messages",
        ),
        (with(json!({ "route": "x" })), "route"),
        (with(json!({ "received_header": "x" })), "received_header"),
        (
            with(json!({ "headers": { "Bcc": "a@example.net" } })),
            "Bcc",
        ),
        (
            with(json!({ "headers": { "X-A": "a\nBcc: b@example.net" } })),
            "line break",
        ),
        (with(json!({ "headers": { "X-A": [] } })), "X-A"),
        (with(json!({ "headers": many })), "too many headers"),
        (
            with(json!({ "headers": [{ "X-A": "1" }, { "x-a": "2" }] })),
            "twice",
        ),
        (
            with(json!({ "to": crowd, "envelope_recipients": ["a@example.net"] })),
            "to and cc",
        ),
        (
            json!({ "mime": "From: a@x.com\nFrom: b@y.com\n\nhi",
            "envelope_recipients": ["a@example.net"] }),
            "more than one From",
        ),
        (with(json!({ "idempotence_key": "" })), "idempotence_key"),
        (
            with(json!({ "mime": mime })),
            "not allowed together with mime",
        ),
        (json!({ "mime": mime }), "envelope_recipients"),
        (
            json!({ "mime": "Subject: x\n\nhi", "envelope_recipients": ["a@example.net"] }),
            "return_path",
        ),
        (
            with(json!({ "attachments": [{ "filename": "a", "content_type": "a/b" }] })),
            "exactly one",
        ),
        (
            with(
                json!({ "attachments": [{ "filename": "a", "content_type": "a/b",
            "content_base64": "?" }] }),
            ),
            "base64",
        ),
        (
            with(
                json!({ "attachments": [{ "filename": "a", "content_type": "a/b", "content": "",
            "content_disposition": "x" }] }),
            ),
            "content_disposition",
        ),
    ] {
        let reply = send(&h, message.clone()).await;
        assert_eq!(reason(&reply), "message_validation_error", "{message}");
        let error = reply["error"].as_str().unwrap();
        assert!(error.contains(word), "{error}");
    }
    assert!(server.taken().is_empty(), "nothing invalid was handed over");
}

#[tokio::test]
async fn who_gets_it_and_who_is_shown() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let copies = json!({
        "cc": [{ "email": "cc@example.net" }], "bcc": ["hidden@example.net", "cc@example.net"],
        "return_path": "bounce@example.com", "id": "my-1",
    });
    let reply = send(&h, with(copies.clone())).await;
    assert_eq!(reply["id"], "my-1");
    let sent = server.taken().remove(0);
    assert_eq!(sent.sender, "bounce@example.com");
    let all = ["john@example.net", "cc@example.net", "hidden@example.net"];
    assert_eq!(sent.recipients, all, "each once");
    assert!(!sent.message.contains("hidden@"));
    assert!(header_of(&sent.message, "Cc")
        .unwrap()
        .contains("cc@example.net"));

    let mut only = copies;
    only["envelope_recipients"] = json!(["real@example.net"]);
    send(&h, with(only)).await;
    let sent = server.taken().remove(0);
    assert_eq!(sent.recipients, ["real@example.net"]);
    assert!(sent.message.contains("john@example.net") && !sent.message.contains("real@"));
}

#[tokio::test]
async fn a_complete_message() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let mime =
        "From: News <news@example.com>\r\nMessage-ID: <1@x>\r\nBcc: no@example.net\r\n\r\nhi";
    let mut message = json!({ "mime": mime, "envelope_recipients": ["a@example.net"],
        "mailclass": "trans" });
    let reply = send(&h, message.clone()).await;
    assert_eq!(reply["message_id"], "1@x");
    message["return_path"] = json!("bounce@example.com");
    message["mime"] = json!("From: news@example.com\n\nhi");
    let reply = send(&h, message).await;
    assert_eq!(
        reply,
        json!({ "success": 1, "result_reason": "success_immediate" })
    );
    let sent = server.taken();
    assert_eq!(sent[0].sender, "news@example.com");
    assert_eq!(sent[0].recipients, ["a@example.net"]);
    assert!(sent[0].message.starts_with("X-Mail-Class: trans\n"));
    assert_eq!(sent[1].sender, "bounce@example.com");
}

#[tokio::test]
async fn an_attachment() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let attachments = json!([
        { "filename": "a.pdf", "content_type": "application/pdf", "content_base64": "JVBE\nRg==",
          "content_disposition": "attachment" },
        { "filename": "l.png", "content_type": "image/png", "content": "raw", "content_id": "logo",
          "allow_content_id_as_localpart_only": true },
    ]);
    let reply = send(
        &h,
        with(json!({ "attachments": attachments, "amp_html": "<html amp4email>" })),
    )
    .await;
    assert_eq!(reason(&reply), "success_immediate");
    let sent = server.taken().remove(0).message;
    for part in ["JVBERg==", "cmF3", "Content-ID: <logo>", "text/x-amp-html"] {
        assert!(sent.contains(part), "{part}: {sent}");
    }
}

#[tokio::test]
async fn what_the_mail_server_says() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let gone = ("gone@example.net", "550 suppressed", true);
    let busy = ("busy@example.net", "451 later", false);
    // (answers, reason, handovers, rejected)
    for (answers, expected, handovers, rejected) in [
        (vec![receipt(1, &[gone])], "success_immediate", 1, 1),
        (vec![receipt(0, &[gone])], "message_validation_error", 1, 1),
        (
            vec![receipt(1, &[busy]), receipt(1, &[])],
            "success_immediate",
            2,
            0,
        ),
        (
            vec![receipt(1, &[gone, busy]), receipt(0, &[busy])],
            "internal_error",
            2,
            2,
        ),
        (
            vec![receipt(1, &[busy]), broken(Stage::Unknown)],
            "internal_error",
            2,
            1,
        ),
        (
            vec![broken(Stage::Waiting)],
            "aborted_after_throttled",
            1,
            0,
        ),
        (vec![broken(Stage::NotTaken)], "internal_error", 1, 0),
        (vec![broken(Stage::Unknown)], "internal_error", 1, 0),
    ] {
        server.then(answers);
        let reply = send(&h, example()).await;
        assert_eq!(reason(&reply), expected, "{reply}");
        let sent = server.taken();
        assert_eq!(sent.len(), handovers);
        if let Some(second) = sent.get(1) {
            assert_eq!(
                second.recipients,
                ["busy@example.net"],
                "only the rest again"
            );
        }
        let named = reply["rejected"].as_array().map_or(0, Vec::len);
        assert_eq!(named, rejected, "{reply}");
    }
}

#[tokio::test]
async fn many_messages() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let mut messages: Vec<_> = (0..500)
        .map(|i| with(json!({ "id": i.to_string() })))
        .collect();
    messages[7]["subject"] = json!(null);
    let results = send_all(&h, messages, 31).await;
    assert_eq!(results.len(), 500);
    for (i, result) in results.iter().enumerate() {
        assert_eq!(result["id"], i.to_string());
        assert_eq!(result["attempted"], 1);
        assert_eq!(result["success"], u8::from(i != 7));
    }
    assert_eq!(server.taken().len(), 499);

    // Eight are under way at a time, so not all of the rest are skipped at once.
    server.then([receipt(1, &[]), broken(Stage::NotTaken)]);
    *server.delay.lock().unwrap() = Duration::from_millis(20);
    let results = send_all(&h, vec![example(); 40], 31).await;
    assert_eq!(reason(&results[1]), "internal_error");
    let last = results.last().unwrap();
    assert_eq!(last["attempted"], 0);
    assert_eq!(reason(last), "skipped_batch_internal_error");
    assert_eq!(
        last["error"],
        "not attempting due to previous internal errors"
    );
    let attempted = results.iter().filter(|r| r["attempted"] == 1).count();
    assert_eq!(attempted, server.taken().len());

    *server.delay.lock().unwrap() = Duration::from_millis(600);
    let results = send_all(&h, vec![example(); 40], 1).await;
    assert_eq!(reason(&results[15]), "success_immediate", "begun in time");
    assert_eq!(reason(&results[16]), "skipped_batch_timeout");
    assert_eq!(results[39]["attempted"], 0);
    assert_eq!(server.taken().len(), 16);
}

#[tokio::test]
async fn a_compressed_request() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let body = json!({ "username": "api", "password": "pw", "message": example() });
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(body.to_string().as_bytes()).unwrap();
    let request = Request::post(SEND)
        .header("content-type", "application/json")
        .header("content-encoding", "gzip")
        .body(Body::from(gz.finish().unwrap()))
        .unwrap();
    h.app.clone().oneshot(request).await.unwrap();
    assert_eq!(server.taken().len(), 1);
}

#[tokio::test]
async fn a_key_counts_once() {
    let Some((h, server)) = setup().await else {
        return;
    };
    let keyed = |key: &str| with(json!({ "idempotence_key": key }));
    let first = send(&h, keyed("1")).await;
    assert_eq!(first["duplicate"], 0);
    let again = send(&h, keyed("1")).await;
    let expected = json!({ "success": 1, "message_id": null, "duplicate": 1,
        "result_reason": "duplicate" });
    assert_eq!(again, expected);
    assert_eq!(server.taken().len(), 1);

    // (first answer, what the second request with the key gets)
    for (i, (answer, expected)) in [
        (broken(Stage::NotTaken), "success_immediate"),
        (broken(Stage::Waiting), "success_immediate"),
        (
            receipt(0, &[("a@example.net", "550", true)]),
            "success_immediate",
        ),
        (broken(Stage::Unknown), "duplicate_in_progress"),
        (uncertain(0), "duplicate_in_progress"),
        (uncertain(1), "duplicate_in_progress"),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("k{i}");
        server.then([answer]);
        assert_eq!(send(&h, keyed(&key)).await["success"], 0);
        assert_eq!(reason(&send(&h, keyed(&key)).await), expected, "{key}");
    }
    // The first attempt was refused for now, and the second broke off.
    let busy = receipt(0, &[("a@example.net", "451", false)]);
    server.then([busy, broken(Stage::Unknown)]);
    send(&h, keyed("later")).await;
    let again = send(&h, keyed("later")).await;
    assert_eq!(reason(&again), "duplicate_in_progress");

    server.taken();
    let results = send_all(&h, vec![keyed("same"); 8], 31).await;
    assert_eq!(server.taken().len(), 1);
    let sent = results.iter().filter(|r| reason(r) == "success_immediate");
    assert_eq!(sent.count(), 1);
}

#[tokio::test]
async fn without_valkey_only_keyed_messages_fail() {
    struct Away;
    #[async_trait::async_trait]
    impl IdempotenceStore for Away {
        async fn claim(&self, _: uuid::Uuid, _: &str) -> DomainResult<Claim> {
            Err(DomainError::dependency("away"))
        }
        async fn settle(&self, _: &Ticket, _: Settlement) -> DomainResult<()> {
            unreachable!()
        }
    }
    let Some(h) = Harness::setup_with(|s| s.idempotence = Arc::new(Away)).await else {
        return;
    };
    add_credential(&h).await;
    let reply = send(&h, with(json!({ "idempotence_key": "1" }))).await;
    assert_eq!(reason(&reply), "internal_error");
    let reply = send(&h, example()).await;
    assert_eq!(reason(&reply), "success_immediate");
    assert_eq!(reply["simulated"], true, "the test server is simulated");
}
