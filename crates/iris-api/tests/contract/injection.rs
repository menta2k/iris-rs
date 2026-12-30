//! T109 + T110 — injection credential CRUD (password never returned) and the
//! GreenArrow-compatible injection endpoint (valid accepted, invalid/disabled
//! rejected).

use std::sync::{Arc, Mutex};

use iris_core::{DomainError, DomainResult};
use iris_mta::{Receipt, Rejection, Submission, Submitter};
use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn credential_crud_never_returns_password() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h.request("POST", "/api/v1/injection-credentials", Some(&t), Some(json!({
        "name": "campaign-sender", "username": "ga-user", "password": "inject-secret", "max_recipients": 50
    }))).await;
    assert_eq!(status, 201, "{body}");
    assert!(
        !body.to_string().contains("inject-secret"),
        "password leaked"
    );
    assert!(body["data"].get("password").is_none());
    let id = body["data"]["id"].as_str().unwrap().to_string();

    let (status, body) = h
        .request("GET", "/api/v1/injection-credentials", Some(&t), None)
        .await;
    assert_eq!(status, 200);
    assert!(!body.to_string().contains("inject-secret"));

    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/injection-credentials/{id}/password"),
            Some(&t),
            Some(json!({
                "password": "rotated"
            })),
        )
        .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn injection_authenticates_credential() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (_, body) = h
        .request(
            "POST",
            "/api/v1/injection-credentials",
            Some(&t),
            Some(json!({
                "name": "c", "username": "sender1", "password": "pw1", "max_recipients": 2
            })),
        )
        .await;
    let id = body["data"]["id"].as_str().unwrap().to_string();

    // Valid credential → accepted (no session token required).
    let (status, body) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({
                "username": "sender1", "password": "pw1", "recipients": ["a@x.com"],
                "message": "From: a@example.com\n\nhi"
            })),
        )
        .await;
    assert_eq!(status, 202, "{body}");
    assert_eq!(body["data"]["accepted"], true);
    assert_eq!(
        body["data"]["simulated"], true,
        "the test server is simulated"
    );

    // Wrong password → 401.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({
                "username": "sender1", "password": "nope", "recipients": ["a@x.com"]
            })),
        )
        .await;
    assert_eq!(status, 401);

    // Too many recipients → 400.
    let (status, _) = h.request("POST", "/api/v1/inject", None, Some(json!({
        "username": "sender1", "password": "pw1", "recipients": ["a@x.com", "b@x.com", "c@x.com"]
    }))).await;
    assert_eq!(status, 400);

    // Disabled credential → 401.
    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/injection-credentials/{id}/enabled"),
            Some(&t),
            Some(json!({
                "enabled": false
            })),
        )
        .await;
    assert_eq!(status, 200);
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inject",
            None,
            Some(json!({
                "username": "sender1", "password": "pw1", "recipients": ["a@x.com"],
                "message": "From: a@example.com\n\nhi"
            })),
        )
        .await;
    assert_eq!(status, 401);
}

/// Answers with what the test sets, and records what was handed over.
#[derive(Default)]
struct FakeServer {
    answer: Mutex<Option<DomainResult<Receipt>>>,
    submitted: Mutex<Vec<Submission>>,
}

#[async_trait::async_trait]
impl Submitter for FakeServer {
    async fn submit(&self, submission: &Submission) -> DomainResult<Receipt> {
        self.submitted.lock().unwrap().push(submission.clone());
        self.answer.lock().unwrap().clone().expect("an answer")
    }
}

fn receipt(accepted: usize, rejected: &[(&str, &str, bool)]) -> DomainResult<Receipt> {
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

#[tokio::test]
async fn injection_reports_what_the_mail_server_said() {
    let server = Arc::new(FakeServer::default());
    let submitter = server.clone();
    let Some(h) = Harness::setup_with(|s| s.submitter = submitter).await else {
        return;
    };
    let t = h.owner_token().await;
    let credential = json!({ "name": "c", "username": "u", "password": "pw", "max_recipients": 9 });
    h.request(
        "POST",
        "/api/v1/injection-credentials",
        Some(&t),
        Some(credential),
    )
    .await;

    let gone = ("b@x.com", "550 no such user", true);
    let busy = ("c@x.com", "451 later", false);
    for (answer, expected) in [
        (receipt(2, &[]), 202),
        (receipt(1, &[gone]), 202),
        (receipt(1, &[busy]), 202),
        (receipt(0, &[gone]), 422),
        (receipt(0, &[gone, busy]), 503),
        (Err(DomainError::dependency("mail server down")), 503),
    ] {
        *server.answer.lock().unwrap() = Some(answer.clone());
        let body = json!({ "username": "u", "password": "pw", "sender": "bounce@x.com",
            "recipients": ["a@x.com", "b@x.com"], "message": "Subject: x\n\nhi" });
        let (status, reply) = h.request("POST", "/api/v1/inject", None, Some(body)).await;
        assert_eq!(status, expected, "{answer:?}: {reply}");
        let text = reply.to_string();
        if let Ok(receipt) = &answer {
            for r in &receipt.rejected {
                assert!(
                    text.contains(&r.reason) && text.contains(&r.address),
                    "{text}"
                );
            }
        }
        if expected == 202 {
            let receipt = answer.unwrap();
            assert_eq!(reply["data"]["accepted"], true);
            assert_eq!(reply["data"]["recipients"], receipt.accepted);
            assert!(reply["data"].get("simulated").is_none());
        }
    }
    let submitted = server.submitted.lock().unwrap();
    assert_eq!(submitted[0].sender, "bounce@x.com");
    assert_eq!(submitted[0].credentials, Some(("u".into(), "pw".into())));
}

#[tokio::test]
async fn injection_checks_the_request() {
    let server = Arc::new(FakeServer::default());
    *server.answer.lock().unwrap() = Some(receipt(1, &[]));
    let submitter = server.clone();
    let Some(h) = Harness::setup_with(|s| s.submitter = submitter).await else {
        return;
    };
    let t = h.owner_token().await;
    let credential = json!({ "name": "c", "username": "u", "password": "pw" });
    h.request(
        "POST",
        "/api/v1/injection-credentials",
        Some(&t),
        Some(credential),
    )
    .await;
    let with_sender = "From: News <news@x.com>\n\nhi";
    for (recipients, message, expected) in [
        (json!(["a@x.com"]), json!(with_sender), 202),
        (json!(["a@x.com"]), json!("Subject: no sender\n\nhi"), 400),
        (json!(["a@x.com"]), json!(null), 400),
        (json!(["a@x.com"]), json!(" "), 400),
        (json!([]), json!(with_sender), 400),
    ] {
        let body = json!({ "username": "u", "password": "pw", "recipients": recipients,
            "message": message });
        let (status, reply) = h.request("POST", "/api/v1/inject", None, Some(body)).await;
        assert_eq!(status, expected, "{message}: {reply}");
    }
    let submitted = server.submitted.lock().unwrap();
    assert_eq!(submitted.len(), 1, "nothing invalid reached the server");
    assert_eq!(submitted[0].sender, "news@x.com");
}

#[tokio::test]
async fn injection_takes_messages_with_attachments() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let credential = json!({ "name": "c", "username": "u", "password": "pw" });
    h.request(
        "POST",
        "/api/v1/injection-credentials",
        Some(&t),
        Some(credential),
    )
    .await;
    let message = format!("From: a@x.com\n\n{}", "x".repeat(5 << 20));
    let body = json!({ "username": "u", "password": "pw", "recipients": ["a@x.com"],
        "message": message });
    let (status, _) = h.request("POST", "/api/v1/inject", None, Some(body)).await;
    assert_eq!(status, 202);
}
