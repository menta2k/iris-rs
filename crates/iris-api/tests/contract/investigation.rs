//! Spec 041 — `/messages/{id}/investigation`, the search filters and their choices.

use serde_json::Value;

use crate::support::Harness;

const URI: &str = "/api/v1/messages";

/// One message that was put off once and then delivered, with its facts.
async fn a_message(h: &Harness) {
    const FACTS: &str = "submitted_via, submitted_by, client_address, submitted_at, vmta_group,
        source_address, dkim_identity, routing_rule, config_version";
    const VALUES: &str = "'10.0.0.5:587', 'app-mailer', '10.0.0.20', now() - interval '1 hour',
        'bulk', '203.0.113.7', 'our.test/s1', 'Newsletters', 12";
    h.exec(&format!(
        "INSERT INTO mail_events (occurred_at, event_key, kumo_id, type, recipient, sender,
             egress_source, response, response_code, attempt, node, {FACTS})
         VALUES (now() - interval '20 minutes', 'k1', 'm1', 'TransientFailure', 'anna@x.com',
             'news@our.test', 'vmta-3', '421 later', 421, 0, 'node-a', {VALUES})"
    ))
    .await;
    h.exec(&format!(
        "INSERT INTO mail_records (occurred_at, kumo_id, type, recipient, sender, egress_source,
             response, response_code, attempt, node, {FACTS})
         VALUES (now() - interval '5 minutes', 'm1', 'Delivery', 'anna@x.com', 'news@our.test',
             'vmta-3', '250 ok', 250, 1, 'node-a', {VALUES})"
    ))
    .await;
}

async fn investigation(h: &Harness, token: &str) -> Value {
    let uri = format!("{URI}/m1/investigation");
    let (status, r) = h.request("GET", &uri, Some(token), None).await;
    assert_eq!(status, 200, "{r}");
    r["data"].clone()
}

#[tokio::test]
async fn the_four_parts_of_a_message() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    a_message(&h).await;
    let d = investigation(&h, &t).await;
    assert_eq!(d["message"]["state"], "delivered");
    assert_eq!(d["message"]["finished"], true);
    assert_eq!(d["recording"]["facts"], true);
    assert_eq!(d["recording"]["facts_now"], false);
    assert_eq!(d["submission"]["by"], "app-mailer");
    assert_eq!(d["submission"]["via"], "10.0.0.5:587");
    assert_eq!(d["submission"]["client_address"], "10.0.0.20");
    assert_eq!(d["routing"]["rule"]["name"], "Newsletters");
    assert_eq!(d["routing"]["group"]["name"], "bulk");
    assert_eq!(d["routing"]["vmta"]["name"], "vmta-3");
    assert_eq!(d["routing"]["source_address"], "203.0.113.7");
    assert_eq!(d["routing"]["node"], "node-a");
    assert_eq!(d["routing"]["config_version"]["number"], 12);
    assert_eq!(d["routing"]["config_version"]["kept"], false);
    assert_eq!(d["authentication"]["dkim"]["signed"], true);
    assert_eq!(d["authentication"]["dkim"]["domain"], "our.test");
    assert_eq!(d["authentication"]["dkim"]["selector"], "s1");
    let attempts = d["delivery"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["result"], "deferred");
    assert_eq!(attempts[0]["code"], 421);
    assert_eq!(attempts[1]["result"], "delivered");
    assert_eq!(d["delivery"]["complete"], true);
    assert_eq!(d["delivery"]["result"]["record_type"], "Delivery");
}

#[tokio::test]
async fn a_change_of_the_configuration_does_not_change_the_message() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    a_message(&h).await;
    h.exec("INSERT INTO vmta_groups (name) VALUES ('bulk')")
        .await;
    let with = investigation(&h, &t).await;
    assert_eq!(with["routing"]["group"]["exists"], true);

    h.exec("UPDATE vmta_groups SET name = 'marketing' WHERE name = 'bulk'")
        .await;
    let after = investigation(&h, &t).await;
    assert_eq!(after["routing"]["group"]["name"], "bulk");
    assert_eq!(after["routing"]["group"]["exists"], false);
    // Nothing else moved.
    let mut expected = with.clone();
    expected["routing"]["group"]["exists"] = false.into();
    assert_eq!(after, expected);
}

#[tokio::test]
async fn a_message_of_before_shows_what_was_not_recorded_as_missing() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO mail_records (kumo_id, type, recipient, sender, response, attempt)
         VALUES ('m1', 'Delivery', 'anna@x.com', 's@y.com', '250 ok', 0)",
    )
    .await;
    h.exec("INSERT INTO vmta_groups (name) VALUES ('bulk')")
        .await;
    let d = investigation(&h, &t).await;
    assert_eq!(d["recording"]["facts"], false);
    assert_eq!(d["submission"]["recorded"], false);
    for missing in [
        &d["submission"]["by"],
        &d["submission"]["via"],
        &d["routing"]["rule"],
        &d["routing"]["group"],
        &d["routing"]["source_address"],
        &d["routing"]["config_version"],
        &d["authentication"]["dkim"],
    ] {
        assert!(missing.is_null(), "{d}");
    }
    assert_eq!(d["routing"]["no_rule"], false);
}

#[tokio::test]
async fn messages_are_found_by_how_they_were_handled() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    a_message(&h).await;
    for (query, found) in [
        ("submitted_by=APP-mailer", 1),
        ("submitted_by=other", 0),
        ("source_address=203.0.113.7&response_code=4xx", 1),
        ("source_address=203.0.113.7&response_code=5xx", 0),
        ("group=bulk", 1),
        ("vmta=vmta-3", 1),
        ("node=node-a", 1),
        ("config_version=12", 1),
        ("config_version=13", 0),
        ("attempts_min=2", 1),
        ("attempts_min=3", 0),
        ("attempts_max=1", 0),
        ("response_code=421", 1),
    ] {
        let uri = format!("{URI}?{query}");
        let (status, r) = h.request("GET", &uri, Some(&t), None).await;
        assert_eq!(status, 200, "{query}: {r}");
        assert_eq!(r["data"].as_array().unwrap().len(), found, "{query}: {r}");
    }
    let uri = format!("{URI}?group=bulk");
    let (_, r) = h.request("GET", &uri, Some(&t), None).await;
    assert_eq!(r["meta"]["needs_facts"], true);
    // No applied configuration notes the facts in this test.
    assert!(r["meta"]["facts_since"].is_null(), "{r}");
    let uri = format!("{URI}?vmta=vmta-3");
    let (_, r) = h.request("GET", &uri, Some(&t), None).await;
    assert_eq!(r["meta"]["needs_facts"], false);
}

#[tokio::test]
async fn filters_that_cannot_be_right_are_refused_by_name() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for (query, name) in [
        ("response_code=6xx", "response_code"),
        ("response_code=abc", "response_code"),
        ("source_address=mail.example.com", "source_address"),
        ("attempts_min=0", "attempts_min"),
        ("attempts_min=5&attempts_max=2", "attempts_min"),
        ("config_version=0", "config_version"),
    ] {
        let uri = format!("{URI}?{query}");
        let (status, r) = h.request("GET", &uri, Some(&t), None).await;
        assert_eq!(status, 400, "{query}: {r}");
        assert!(r.to_string().contains(name), "{query}: {r}");
    }
}

#[tokio::test]
async fn the_choices_and_the_permission() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    a_message(&h).await;
    let uri = format!("{URI}/filters");
    let (status, r) = h.request("GET", &uri, Some(&t), None).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["data"]["nodes"][0], "node-a");
    assert!(r["data"]["providers"].as_array().unwrap().len() > 3);
    assert!(r["data"]["facts_since"].is_null());

    for uri in [format!("{URI}/filters"), format!("{URI}/m1/investigation")] {
        let (status, _) = h.request("GET", &uri, None, None).await;
        assert_eq!(status, 401, "{uri}");
    }
    let (status, _) = h
        .request(
            "GET",
            &format!("{URI}/nothing/investigation"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 404);
    // No secret and no content in what is shown.
    let (_, r) = h
        .request("GET", &format!("{URI}/m1/investigation"), Some(&t), None)
        .await;
    let text = r.to_string();
    for word in ["password", "private_key", "secret", "body"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
}

#[tokio::test]
async fn event_ids_and_header_ids_are_not_investigation_ids() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let mail = h.token_with("mail:read").await;
    let settings = h.token_with("settings:read").await;
    a_message(&h).await;
    let (status, events) = h
        .request("GET", "/api/v1/mail-records", Some(&mail), None)
        .await;
    assert_eq!(status, 200);
    let row = &events["data"][0];
    assert_eq!(row["kumo_id"], "m1");
    assert_eq!(investigation(&h, &mail).await["message"]["id"], "m1");

    for id in [row["id"].as_str().unwrap(), "%3Cclient%40header.test%3E"] {
        let path = format!("{URI}/{id}/investigation");
        assert_eq!(h.request("GET", &path, Some(&mail), None).await.0, 404);
    }
    let path = format!("{URI}/m1/investigation");
    let (status, denied) = h.request("GET", &path, Some(&settings), None).await;
    assert_eq!(status, 403);
    assert!(denied.get("data").is_none());
}
