//! Spec 026: signed return addresses are one setting for all nodes.

use serde_json::{json, Value};

use crate::support::Harness;

const URI: &str = "/api/v1/global-settings";
const RECORDS: &str = "/api/v1/global-settings/return-addresses";

async fn setup() -> Option<(Harness, String)> {
    let h = Harness::setup().await?;
    h.exec(
        "INSERT INTO dkim_domains (domain, selector, public_key, private_key, enabled)
         VALUES ('cars.test', 's1', 'p', 'x', true), ('jobs.test', 's1', 'p', 'x', true)",
    )
    .await;
    h.exec(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain)
         VALUES ('node-1', '8.8.8.1', 'mx10.example.net'), ('node-2', '8.8.8.2', 'mx11.example.net'),
                ('inner', '10.0.0.1', 'mx11.example.net')",
    )
    .await;
    let token = h.owner_token().await;
    Some((h, token))
}

fn body(bounce_domain: &str, on: Value) -> Value {
    let mut body = json!({
        "bounce_domain": bounce_domain, "suppression_ttl_secs": 2_592_000,
        "auto_suppress_hard_bounces": true, "soft_bounce_threshold": 5,
        "fbl_require_verification": true
    });
    if !on.is_null() {
        body["signed_return_addresses"] = on;
    }
    body
}

async fn put(h: &Harness, t: &str, body: Value) -> (u16, Value) {
    let (status, reply) = h.request("PUT", URI, Some(t), Some(body)).await;
    (status.as_u16(), reply)
}

#[tokio::test]
async fn turning_it_on_changes_the_policy_and_lists_the_records() {
    let Some((h, t)) = setup().await else { return };
    let (_, before) = h.request("GET", RECORDS, Some(&t), None).await;
    assert_eq!(before["data"]["enabled"], false, "{before}");
    assert_eq!(before["data"]["domains"], json!([]));

    let (status, reply) = put(&h, &t, body("Bounce.K2.{domain}", json!(true))).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["data"]["signed_return_addresses"], true);
    assert_eq!(reply["data"]["bounce_domain"], "bounce.k2.{domain}");

    let (_, records) = h.request("GET", RECORDS, Some(&t), None).await;
    assert_eq!(records["data"]["from_file"], false);
    assert_eq!(
        records["data"]["domains"][0],
        json!({
            "from_domain": "cars.test", "bounce_domain": "bounce.k2.cars.test",
            "mx": ["mx10.example.net", "mx11.example.net"],
            "spf": "v=spf1 ip4:8.8.8.1 ip4:8.8.8.2 -all"
        })
    );
    assert_eq!(records["data"]["domains"].as_array().unwrap().len(), 2);

    // Clients that do not know the setting leave it as it is.
    let (_, reply) = put(&h, &t, body("bounce.k2.{domain}", Value::Null)).await;
    assert_eq!(reply["data"]["signed_return_addresses"], true);
}

#[tokio::test]
async fn settings_that_cannot_work_are_refused() {
    let Some((h, t)) = setup().await else { return };
    for (domain, on, reason) in [
        ("", true, "need a bounce_domain"),
        ("{domain}", true, "{domain} once"),
        ("{domain}", false, "{domain} once"),
        ("bounce{domain}", true, "{domain} once"),
        ("jobs.test", true, "jobs.test is a sending domain"),
    ] {
        let (status, reply) = put(&h, &t, body(domain, json!(on))).await;
        assert_eq!(status, 400, "{domain}: {reply}");
        assert!(reply.to_string().contains(reason), "{domain}: {reply}");
    }
    // It stays possible to turn it off, and to prepare a pattern.
    for (domain, on) in [
        ("bounce.{domain}", false),
        ("bounce.{domain}", true),
        ("", false),
    ] {
        let (status, reply) = put(&h, &t, body(domain, json!(on))).await;
        assert_eq!(status, 200, "{domain}: {reply}");
    }
}

#[tokio::test]
async fn reading_the_records_needs_the_permission() {
    let Some((h, _)) = setup().await else { return };
    let (status, _) = h.request("GET", RECORDS, None, None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn the_self_test_looks_for_the_way_back() {
    let Some((h, t)) = setup().await else { return };
    let names = || async {
        let (status, r) = h
            .request("POST", "/api/v1/tools/self-test", Some(&t), Some(json!({})))
            .await;
        assert_eq!(status, 200, "{r}");
        let groups = r["data"]["groups"].as_array().unwrap().clone();
        groups
            .iter()
            .flat_map(|g| g["results"].as_array().unwrap().clone())
            .map(|r| {
                let text = |f: &str| r[f].as_str().unwrap_or_default().to_string();
                (text("check_name"), text("target_label"), text("status"))
            })
            .filter(|(name, _, _)| name.starts_with("bounce_"))
            .collect::<Vec<_>>()
    };
    assert_eq!(names().await, []);
    put(&h, &t, body("bounce.{domain}", json!(true))).await;
    let found = names().await;
    for domain in ["bounce.cars.test", "bounce.jobs.test"] {
        assert!(
            found
                .iter()
                .any(|(n, l, _)| n == "bounce_mx" && l == domain),
            "{found:?}"
        );
    }
    let listener = |found: &[(String, String, String)]| {
        let mut all = found.iter().filter(|(n, _, _)| n == "bounce_listener");
        all.next().unwrap().2.clone()
    };
    assert_eq!(listener(&found), "warn");
    h.exec("INSERT INTO listeners (name, kind, bind, port, hostname) VALUES ('mx', 'inbound-mx', '0.0.0.0', 25, 'mx10.example.net')")
        .await;
    assert_eq!(listener(&names().await), "pass");

    // Something else comes to use a bounce domain later.
    h.exec(
        "INSERT INTO dkim_domains (domain, selector, public_key, private_key, enabled)
         VALUES ('bounce.cars.test', 's1', 'p', 'x', true)",
    )
    .await;
    let found = names().await;
    assert!(
        found
            .iter()
            .any(|(n, _, s)| n == "bounce_domain_use" && s == "fail"),
        "{found:?}"
    );
    let (_, records) = h.request("GET", RECORDS, Some(&t), None).await;
    let problem = records["data"]["problem"].as_str().unwrap();
    assert!(
        problem.starts_with("bounce.cars.test is a sending domain"),
        "{problem}"
    );
}
