//! Spec 012 — `/messages`.

use crate::support::Harness;

const URI: &str = "/api/v1/messages";

#[tokio::test]
async fn a_message_can_be_found_and_followed() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO mail_records (kumo_id, type, recipient, sender, response, attempt)
         VALUES ('m1', 'Delivery', 'Anna@x.com', 's@y.com', '250 ok', 0)",
    )
    .await;
    let (status, r) = h
        .request(
            "GET",
            &format!("{URI}?recipient=anna@x.com"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["data"][0]["message_id"], "m1");
    assert_eq!(r["data"][0]["status"], "Delivery");
    assert_eq!(r["meta"]["has_more"], false);

    let raw = format!(
        "Feedback-Type: abuse\r\nOriginal-Mail-From: {}\r\n",
        iris_core::encode_verp_return_path(
            "m1",
            crate::support::VERP_SECRET.as_bytes(),
            "bounce.test",
            16
        )
    );
    let ingest = "/api/v1/feedback-reports/ingest";
    let (status, _) = h.request("POST", ingest, Some(&t), Some(raw.into())).await;
    assert_eq!(status, 200);

    let (status, r) = h.request("GET", &format!("{URI}/m1"), Some(&t), None).await;
    assert_eq!(status, 200, "{r}");
    let events = r["data"]["events"].as_array().unwrap();
    assert_eq!(events[0]["kind"], "result");
    assert_eq!(events[0]["type"], "Delivery");
    assert_eq!(events[0]["attempt"], 1);
    assert_eq!(events[1]["kind"], "complaint");
    assert_eq!(r["data"]["details_recorded"], false);
}

#[tokio::test]
async fn useless_searches_are_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for (query, want) in [
        ("", 400),
        ("?recipient=%20", 400),
        ("?from=2026-01-01T00:00:00Z", 400),
        ("?recipient=a&from=2020-01-01T00:00:00Z", 400),
        ("?recipient=a&from=yesterday", 400),
        (
            "?recipient=a&from=2026-01-01T00:00:00Z&to=2026-02-01T00:00:00Z",
            200,
        ),
        ("?message_id=x'--", 200),
        ("/unknown", 404),
        ("/%00", 404),
        ("/storage-estimate", 200),
    ] {
        let (status, r) = h
            .request("GET", &format!("{URI}{query}"), Some(&t), None)
            .await;
        assert_eq!(status, want, "{query}: {r}");
    }
}

#[tokio::test]
async fn reading_mail_needs_its_permission() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.token_with("dashboard:read").await;
    for path in ["?recipient=a", "/m1", "/storage-estimate"] {
        let uri = format!("{URI}{path}");
        assert_eq!(
            h.request("GET", &uri, Some(&t), None).await.0,
            403,
            "{path}"
        );
        assert_eq!(h.request("GET", &uri, None, None).await.0, 401, "{path}");
    }
}
