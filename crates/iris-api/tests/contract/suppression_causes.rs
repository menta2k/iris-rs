//! Spec 037 — contract tests for the policy per cause of failed deliveries.

use serde_json::{json, Value};

use crate::support::Harness;

const CAUSES: &str = "/api/v1/suppression-causes";

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = (!body.is_null()).then_some(body);
    let (status, body) = h.request(method, path, Some(t), body).await;
    (status.as_u16(), body)
}

fn of<'a>(list: &'a Value, cause: &str) -> &'a Value {
    list["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["cause"] == cause)
        .unwrap_or_else(|| panic!("{cause} in {list}"))
}

#[tokio::test]
async fn every_cause_is_listed_with_its_policy_and_numbers() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO mail_records (occurred_at, kumo_id, type, recipient, response, cause)
         VALUES (now() - interval '1 hour', 'k1', 'Bounce', 'a@w.test', '550 5.1.1', 'mailbox_missing'),
                (now() - interval '8 days', 'k0', 'Bounce', 'a@w.test', '550 5.1.1', 'mailbox_missing')",
    )
    .await;
    h.exec(
        "INSERT INTO mail_events (occurred_at, event_key, kumo_id, type, recipient, response, cause)
         VALUES (now() - interval '2 hours', 'e1', 'k2', 'TransientFailure', 'b@w.test', '452', 'mailbox_full'),
                (now() - interval '3 hours', 'e2', 'k2', 'TransientFailure', 'b@w.test', '452', 'mailbox_full'),
                (now() - interval '3 hours', 'e3', 'k3', 'TransientFailure', 'c@w.test', '451', 'temporary')",
    )
    .await;
    h.exec(
        "INSERT INTO cause_events (cause, target, kind, failures, step)
         VALUES ('mailbox_full', 'b@w.test', 'would', 3, 0),
                ('mailbox_missing', 'a@w.test', 'suppressed', 1, 1)",
    )
    .await;

    let (status, list) = call(&h, &t, "GET", CAUSES, Value::Null).await;
    assert_eq!(status, 200, "{list}");
    let names: Vec<&str> = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["cause"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "domain_missing",
            "mailbox_missing",
            "mailbox_full",
            "mailbox_disabled",
            "content",
            "sender_blocked",
            "temporary",
            "unknown"
        ]
    );
    assert_eq!(list["meta"]["days"], 7);

    let full = of(&list, "mailbox_full");
    assert_eq!(full["label"], "Mailbox full");
    assert_eq!(
        full["policy"],
        json!({ "mode": "watch", "threshold": 3, "period_secs": 259_200,
                "durations": [604_800, 2_592_000],
                "description": "after 3 such failures within 3 days, for 7 days, then for 30 days" })
    );
    assert_eq!(
        full["numbers"],
        json!({ "failures": 2, "suppressed": 0, "would": 1 })
    );
    let missing = of(&list, "mailbox_missing");
    assert_eq!(missing["policy"]["mode"], "on");
    assert_eq!(missing["policy"]["period_secs"], Value::Null);
    assert_eq!(
        missing["numbers"],
        json!({ "failures": 1, "suppressed": 1, "would": 0 }),
        "the last 7 days only"
    );
    // Our fault or nobody's: no policy can exist.
    for never in ["content", "sender_blocked", "temporary", "unknown"] {
        assert_eq!(of(&list, never)["policy"], Value::Null, "{never}");
        assert_eq!(of(&list, never)["can_suppress"], false);
    }
    assert_eq!(of(&list, "temporary")["numbers"]["failures"], 1);

    let (status, events) = call(&h, &t, "GET", &format!("{CAUSES}/events"), Value::Null).await;
    assert_eq!(status, 200, "{events}");
    let events = events["data"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    let watched = events.iter().find(|e| e["suppressed"] == false).unwrap();
    assert_eq!(
        (&watched["cause"], &watched["target"], &watched["failures"]),
        (&json!("mailbox_full"), &json!("b@w.test"), &json!(3))
    );
}

#[tokio::test]
async fn a_policy_is_changed_checked_and_audited() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let path = format!("{CAUSES}/mailbox_full");
    let new = json!({ "mode": "on", "threshold": 5, "period_secs": 604_800,
                      "durations": [86_400, 0] });
    let (status, body) = call(&h, &t, "PUT", &path, new.clone()).await;
    assert_eq!(status, 200, "{body}");
    let mut stored = new.clone();
    stored["description"] = json!("after 5 such failures within 7 days, for 1 day, then for good");
    assert_eq!(body["data"]["policy"], stored);
    let (_, list) = call(&h, &t, "GET", CAUSES, Value::Null).await;
    assert_eq!(of(&list, "mailbox_full")["policy"], stored);
    h.assert_audit(&t, "cause_policy.update", true, &[]).await;

    for bad in [
        json!({ "mode": "sometimes", "threshold": 1, "durations": [60] }),
        json!({ "mode": "on", "threshold": 0, "durations": [60] }),
        json!({ "mode": "on", "threshold": 3, "durations": [60] }),
        json!({ "mode": "on", "threshold": 1, "period_secs": 600, "durations": [60] }),
        json!({ "mode": "on", "threshold": 1, "durations": [] }),
        json!({ "mode": "on", "threshold": 1, "durations": [60, 60, 60, 60] }),
        json!({ "mode": "on", "threshold": 1, "durations": [0, 60] }),
        json!({ "mode": "on", "threshold": 1 }),
    ] {
        let (status, body) = call(&h, &t, "PUT", &path, bad.clone()).await;
        assert!(status == 400 || status == 422, "{bad}: {status} {body}");
    }
    // What can never suppress has no policy, and neither has what does not exist.
    let at_once = json!({ "mode": "on", "threshold": 1, "durations": [60] });
    for cause in [
        "sender_blocked",
        "content",
        "temporary",
        "unknown",
        "nonsense",
    ] {
        let path = format!("{CAUSES}/{cause}");
        let (status, body) = call(&h, &t, "PUT", &path, at_once.clone()).await;
        assert!(status == 400 || status == 404, "{cause}: {status} {body}");
    }
    let (_, list) = call(&h, &t, "GET", CAUSES, Value::Null).await;
    assert_eq!(of(&list, "sender_blocked")["policy"], Value::Null);
    assert_eq!(
        of(&list, "mailbox_full")["policy"],
        stored,
        "refused changes change nothing"
    );
}

#[tokio::test]
async fn reading_and_changing_need_their_permissions() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let nobody = h.token_with("mail:read").await;
    let reader = h.token_with("suppression:read").await;
    let body = json!({ "mode": "off", "threshold": 1, "durations": [60] });
    let path = format!("{CAUSES}/mailbox_missing");
    for uri in [CAUSES.to_string(), format!("{CAUSES}/events")] {
        assert_eq!(call(&h, &nobody, "GET", &uri, Value::Null).await.0, 403);
        assert_eq!(call(&h, &reader, "GET", &uri, Value::Null).await.0, 200);
    }
    assert_eq!(call(&h, &reader, "PUT", &path, body.clone()).await.0, 403);
    let writer = h.token_with("suppression:write").await;
    assert_eq!(call(&h, &writer, "PUT", &path, body).await.0, 200);
    let (status, _) = h.request("GET", CAUSES, None, None).await;
    assert_eq!(status.as_u16(), 401);
}

#[tokio::test]
async fn an_answer_can_be_tried() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let try_ = |answer: &'static str| {
        let (h, t) = (&h, &t);
        async move {
            let body = json!({ "response": answer });
            let (status, r) = call(h, t, "POST", "/api/v1/bounce-rules/test", body).await;
            assert_eq!(status, 200, "{r}");
            r["data"].clone()
        }
    };
    let full = try_("452 4.2.2 The recipient's inbox is out of storage space").await;
    assert_eq!(full["cause"], "mailbox_full");
    assert_eq!(full["cause_label"], "Mailbox full");
    assert_eq!(full["assigned_by"], Value::Null);
    assert_eq!(full["outcome"], "watch");
    let text = full["summary"].as_str().unwrap();
    assert!(text.contains("3 such failures within 3 days"), "{text}");
    assert!(text.contains("only watches"), "{text}");

    let missing = try_("550 5.1.1 User unknown").await;
    assert_eq!(
        (&missing["cause"], &missing["outcome"]),
        (&json!("mailbox_missing"), &json!("policy"))
    );
    assert!(
        missing["summary"]
            .as_str()
            .unwrap()
            .contains("at once, for 30 days"),
        "{missing}"
    );

    let blocked = try_("550 5.7.1 Client host blocked using zen.spamhaus.org").await;
    assert_eq!(
        (&blocked["cause"], &blocked["outcome"]),
        (&json!("sender_blocked"), &json!("as_before"))
    );
    assert!(
        blocked["summary"]
            .as_str()
            .unwrap()
            .contains("never suppresses"),
        "{blocked}"
    );
    // What the endpoint said before is still there.
    assert_eq!(blocked["action"], "none");
    assert!(blocked["explanation"].is_string());

    // A rule gives the cause, before Iris's own recognition.
    let rule = json!({ "pattern": "taking a nap", "action": "assign", "cause": "mailbox_full" });
    let (status, made) = call(&h, &t, "POST", "/api/v1/bounce-rules", rule).await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(made["data"]["cause"], "mailbox_full");
    let nap = try_("450 the mailbox is taking a nap").await;
    assert_eq!(nap["cause"], "mailbox_full");
    assert_eq!(nap["assigned_by"]["id"], made["data"]["id"]);

    for bad in [
        json!({ "pattern": "napping", "action": "assign" }),
        json!({ "pattern": "napping", "action": "assign", "cause": "unknown" }),
        json!({ "pattern": "napping", "action": "assign", "cause": "nonsense" }),
        json!({ "pattern": "napping", "action": "ignore", "cause": "mailbox_full" }),
    ] {
        let (status, _) = call(&h, &t, "POST", "/api/v1/bounce-rules", bad.clone()).await;
        assert!(status == 400 || status == 422, "{bad}: {status}");
    }
    // Changing what the rule does drops its cause.
    let id = made["data"]["id"].as_str().unwrap();
    let path = format!("/api/v1/bounce-rules/{id}");
    let (status, changed) = call(&h, &t, "PATCH", &path, json!({ "action": "ignore" })).await;
    assert_eq!(status, 200, "{changed}");
    assert!(changed["data"].get("cause").is_none(), "{changed}");
}

#[tokio::test]
async fn mail_logs_show_and_filter_by_the_cause() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO mail_records (occurred_at, kumo_id, type, recipient, domain, response, cause)
         VALUES (now() - interval '1 minute', 'k1', 'Bounce', 'a@w.test', 'w.test', '550 5.1.1 no', 'mailbox_missing'),
                (now() - interval '2 minutes', 'k2', 'Delivery', 'b@w.test', 'w.test', '250 ok', NULL)",
    )
    .await;
    h.exec(
        "INSERT INTO mail_events (occurred_at, event_key, kumo_id, type, recipient, domain, response, cause)
         VALUES (now() - interval '3 minutes', 'e1', 'k3', 'TransientFailure', 'c@w.test', 'w.test', '452 full', 'mailbox_full')",
    )
    .await;
    let (status, r) = call(
        &h,
        &t,
        "GET",
        "/api/v1/mail-records?domain=w.test",
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{r}");
    let causes: Vec<&Value> = r["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["cause"])
        .collect();
    assert_eq!(
        causes,
        [
            &json!("mailbox_missing"),
            &Value::Null,
            &json!("mailbox_full")
        ]
    );

    let uri = "/api/v1/mail-records?domain=w.test&cause=mailbox_full";
    let (status, r) = call(&h, &t, "GET", uri, Value::Null).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["meta"]["total"], 1);
    assert_eq!(r["data"][0]["recipient"], "c@w.test");

    let (status, r) = call(&h, &t, "GET", "/api/v1/messages/k3", Value::Null).await;
    assert_eq!(status, 200, "{r}");
    assert!(r.to_string().contains("\"cause\":\"mailbox_full\""), "{r}");
}
