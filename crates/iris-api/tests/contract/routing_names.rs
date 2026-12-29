//! Spec 029: names of routing rules, and the mail that matched them.

use serde_json::{json, Value};

use crate::support::Harness;

const RULES: &str = "/api/v1/routing-rules";

async fn setup() -> Option<(Harness, String)> {
    let h = Harness::setup().await?;
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ('v1', '10.0.0.1', 'v1.test')",
    )
    .await;
    Some((h, t))
}

fn rule(name: Value) -> Value {
    let mut body = json!({ "match_recipient": "x.test", "egress_pool": "v1" });
    if !name.is_null() {
        body["name"] = name;
    }
    body
}

#[tokio::test]
async fn a_rule_has_a_name_of_its_own() {
    let Some((h, t)) = setup().await else { return };
    let post = |name: Value| h.request("POST", RULES, Some(&t), Some(rule(name)));
    let (status, made) = post(json!(" News ")).await;
    assert_eq!(
        (status.as_u16(), &made["data"]["name"]),
        (201, &json!("News"))
    );
    assert_eq!(post(json!("nEWS")).await.0, 409);
    for bad in ["  ", "a\nb", &"x".repeat(101)] {
        assert_eq!(post(json!(bad)).await.0, 400, "{bad:?}");
    }
    let (status, unnamed) = post(Value::Null).await;
    assert_eq!(status, 201, "clients that do not know the name");
    assert_eq!(unnamed["data"]["name"], "x.test to v1");
    assert_eq!(post(json!("x.test to v1")).await.0, 409);
    let two = format!("{RULES}/{}", unnamed["data"]["id"].as_str().unwrap());
    let mut moved = rule(json!("x.test to v1"));
    moved["match_recipient"] = json!("y.test");
    let (_, r) = h.request("PATCH", &two, Some(&t), Some(moved)).await;
    assert_eq!(r["data"]["name"], "y.test to v1", "still generated");

    let one = format!("{RULES}/{}", made["data"]["id"].as_str().unwrap());
    let patch = |name: Value| h.request("PATCH", &one, Some(&t), Some(rule(name)));
    assert_eq!(
        patch(Value::Null).await.1["data"]["name"],
        "News",
        "is kept"
    );
    let (status, renamed) = patch(json!("news")).await;
    assert_eq!(
        (status.as_u16(), &renamed["data"]["name"]),
        (200, &json!("news"))
    );
    assert_eq!(patch(json!("Y.test to v1")).await.0, 409);
}

#[tokio::test]
async fn mail_is_found_by_its_rule() {
    let Some((h, t)) = setup().await else { return };
    h.exec(
        "INSERT INTO mail_records (occurred_at, kumo_id, type, routing_rule)
         VALUES (now(), 'a', 'Delivery', 'News'), (now(), 'b', 'Delivery', ''),
                (now(), 'c', 'Delivery', NULL)",
    )
    .await;
    for (query, ids) in [
        ("rule=News", vec!["a"]),
        ("q=News", vec!["a"]),
        ("no_rule=true", vec!["b"]),
        ("rule=", vec!["a", "b", "c"]),
    ] {
        let uri = format!("/api/v1/mail-records?{query}");
        let (status, r) = h.request("GET", &uri, Some(&t), None).await;
        assert_eq!(status, 200, "{r}");
        let rows = r["data"].as_array().unwrap();
        let mut got: Vec<_> = rows
            .iter()
            .map(|m| m["kumo_id"].as_str().unwrap())
            .collect();
        got.sort_unstable();
        assert_eq!(got, ids, "{query}");
    }
}

#[tokio::test]
async fn the_dashboard_has_numbers_per_rule() {
    let Some((h, t)) = setup().await else { return };
    h.exec(
        "INSERT INTO routing_stats_hourly (hour, rule, kind, count) VALUES
             (date_trunc('hour', now(), 'UTC'), 'News', 'delivered', 90),
             (date_trunc('hour', now(), 'UTC'), 'News', 'bounced', 10),
             (date_trunc('hour', now(), 'UTC'), '', 'delivered', 5),
             (date_trunc('hour', now(), 'UTC') - interval '6 hours', 'Old', 'delivered', 7)",
    )
    .await;
    let uri = |hours: u32| format!("/api/v1/analytics/routing-rules?hours={hours}");
    let (status, r) = h.request("GET", &uri(6), Some(&t), None).await;
    assert_eq!(status, 200, "{r}");
    let rows = &r["data"]["rows"];
    assert_eq!(
        (&rows[0]["rule"], &rows[1]["rule"]),
        (&json!("News"), &json!(""))
    );
    assert_eq!(
        (&rows[0]["bounce_rate"], rows.as_array().unwrap().len()),
        (&json!(0.1), 2)
    );
    assert_eq!(h.request("GET", &uri(5), Some(&t), None).await.0, 400);
    let other = h.token_with("mail:read").await;
    assert_eq!(h.request("GET", &uri(6), Some(&other), None).await.0, 403);
}
