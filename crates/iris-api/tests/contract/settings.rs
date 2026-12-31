//! Spec 009 US3 — global settings are validated and audited, and say when they
//! take effect.

use serde_json::{json, Value};

use crate::support::Harness;

const URI: &str = "/api/v1/global-settings";

fn body(field: &str, value: Value) -> Value {
    let mut b = json!({
        "bounce_domain": "", "suppression_ttl_secs": 2_592_000,
        "auto_suppress_hard_bounces": true, "soft_bounce_threshold": 5,
        "fbl_require_verification": true
    });
    b[field] = value;
    b
}

#[tokio::test]
async fn values_outside_the_limits_are_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for (field, value, want) in [
        ("suppression_ttl_secs", json!(-1), 400),
        ("suppression_ttl_secs", json!(315_360_001), 400),
        ("suppression_ttl_secs", json!(0), 200),
        ("suppression_ttl_secs", json!(315_360_000), 200),
        ("soft_bounce_threshold", json!(-1), 400),
        ("soft_bounce_threshold", json!(1_001), 400),
        ("soft_bounce_threshold", json!(0), 200),
        ("bounce_domain", json!("not a domain"), 400),
        ("bounce_domain", json!("x'] = os.execute('id') --"), 400),
        ("bounce_domain", json!(""), 200),
    ] {
        let b = body(field, value.clone());
        let (status, reply) = h.request("PUT", URI, Some(&t), Some(b)).await;
        assert_eq!(status, want, "{field}={value}: {reply}");
    }
    let b = body("bounce_domain", json!(" Bounce.Example.COM. "));
    let (_, reply) = h.request("PUT", URI, Some(&t), Some(b)).await;
    assert_eq!(reply["data"]["bounce_domain"], "bounce.example.com");
}

#[tokio::test]
async fn every_setting_says_when_it_applies() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (_, reply) = h.request("GET", URI, Some(&t), None).await;
    let applies = reply["applies"].as_object().expect("applies");
    for name in reply["data"].as_object().unwrap().keys() {
        let want = if [
            "bounce_domain",
            "signed_return_addresses",
            "record_message_events",
            "cluster_throttles",
            "add_message_id",
            "record_message_facts",
            "max_retry_secs",
        ]
        .contains(&name.as_str())
        {
            "apply"
        } else {
            "live"
        };
        assert_eq!(applies[name], want, "{name}");
    }
}

#[tokio::test]
async fn a_change_is_audited_with_old_and_new_values() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let b = body("soft_bounce_threshold", json!(9));
    h.request("PUT", URI, Some(&t), Some(b)).await;
    let (_, log) = h.request("GET", "/api/v1/audit", Some(&t), None).await;
    let entry = log["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "global_settings.update")
        .unwrap_or_else(|| panic!("no audit entry: {log}"));
    assert_eq!(entry["detail"]["old"]["soft_bounce_threshold"], 5);
    assert_eq!(entry["detail"]["new"]["soft_bounce_threshold"], 9);
}

/// Spec 012: clients that do not know the setting leave it as it is.
#[tokio::test]
async fn recording_message_events_changes_the_pending_configuration() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let revision = || async {
        let (_, r) = h
            .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
            .await;
        r["revision"].clone()
    };
    let before = revision().await;
    let on = body("record_message_events", json!(true));
    h.request("PUT", URI, Some(&t), Some(on)).await;
    let (_, r) = h
        .request(
            "PUT",
            URI,
            Some(&t),
            Some(body("soft_bounce_threshold", json!(9))),
        )
        .await;
    assert_eq!(r["data"]["record_message_events"], true);
    assert_ne!(revision().await, before);
    let off = body("record_message_events", json!(false));
    h.request("PUT", URI, Some(&t), Some(off)).await;
    assert_eq!(revision().await, before);

    // Spec 036. An older client does not send it, which keeps the value.
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["add_message_id"], false);
    let on = body("add_message_id", json!(true));
    h.request("PUT", URI, Some(&t), Some(on)).await;
    let mut older = body("soft_bounce_threshold", json!(7));
    older.as_object_mut().unwrap().remove("add_message_id");
    let (_, r) = h.request("PUT", URI, Some(&t), Some(older)).await;
    assert_eq!(r["data"]["add_message_id"], true);
    assert_ne!(revision().await, before);
    let (_, preview) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
        .await;
    assert!(preview.to_string().contains("MISSING_MESSAGE_ID_HEADER"));
    let off = body("add_message_id", json!(false));
    h.request("PUT", URI, Some(&t), Some(off)).await;
    assert_eq!(revision().await, before);

    // Spec 041. Off at first; an older client keeps it; off again is the policy of before.
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["record_message_facts"], false);
    let on = body("record_message_facts", json!(true));
    h.request("PUT", URI, Some(&t), Some(on)).await;
    let mut older = body("soft_bounce_threshold", json!(6));
    older
        .as_object_mut()
        .unwrap()
        .remove("record_message_facts");
    let (_, r) = h.request("PUT", URI, Some(&t), Some(older)).await;
    assert_eq!(r["data"]["record_message_facts"], true);
    assert_ne!(revision().await, before);
    let off = body("record_message_facts", json!(false));
    h.request("PUT", URI, Some(&t), Some(off)).await;
    assert_eq!(revision().await, before);
}

/// Spec 037: how long mail is retried. Empty: as long as KumoMTA does by itself.
#[tokio::test]
async fn the_retry_time_is_limited_and_changes_the_pending_configuration() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let preview = || async {
        let (_, r) = h
            .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
            .await;
        r.to_string()
    };
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["max_retry_secs"], Value::Null);
    assert!(!preview().await.contains("max_age"));

    for (value, want) in [
        (json!(599), 400),
        (json!(2_592_001), 400),
        (json!(-5), 400),
        (json!(600), 200),
        (json!(2_592_000), 200),
        (json!(172_800), 200),
    ] {
        let b = body("max_retry_secs", value.clone());
        let (status, r) = h.request("PUT", URI, Some(&t), Some(b)).await;
        assert!(
            status.as_u16() == want || (want == 400 && status.as_u16() == 422),
            "{value}: {status} {r}"
        );
    }
    assert!(preview().await.contains("max_age = '172800s'"));

    // An older client does not send it, which keeps the value; null clears it.
    let older = body("soft_bounce_threshold", json!(7));
    let (_, r) = h.request("PUT", URI, Some(&t), Some(older)).await;
    assert_eq!(r["data"]["max_retry_secs"], 172_800);
    let cleared = body("max_retry_secs", Value::Null);
    let (status, r) = h.request("PUT", URI, Some(&t), Some(cleared)).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["data"]["max_retry_secs"], Value::Null);
    assert!(!preview().await.contains("max_age"));
}

/// The DNS servers that the checks ask are a setting for the whole cluster.
#[tokio::test]
async fn dns_servers_for_checks_are_validated_and_stored() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (_, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(r["data"]["check_dns_servers"], json!([]));
    assert_eq!(r["applies"]["check_dns_servers"], "live");

    let chosen = body(
        "check_dns_servers",
        json!(["1.1.1.1", " 8.8.8.8:5353 ", "", "1.1.1.1"]),
    );
    let (status, r) = h.request("PUT", URI, Some(&t), Some(chosen)).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(
        r["data"]["check_dns_servers"],
        json!(["1.1.1.1:53", "8.8.8.8:5353"])
    );

    for bad in [
        json!(["dns.example.com"]),
        json!(["1.1.1.1", "1.0.0.1", "8.8.8.8", "8.8.4.4", "9.9.9.9"]),
    ] {
        let (status, r) = h
            .request(
                "PUT",
                URI,
                Some(&t),
                Some(body("check_dns_servers", bad.clone())),
            )
            .await;
        assert!(matches!(status.as_u16(), 400 | 422), "{bad}: {status} {r}");
    }

    // An older client does not send it, which keeps the value; an empty list clears it.
    let older = body("soft_bounce_threshold", json!(7));
    let (_, r) = h.request("PUT", URI, Some(&t), Some(older)).await;
    assert_eq!(
        r["data"]["check_dns_servers"],
        json!(["1.1.1.1:53", "8.8.8.8:5353"])
    );
    let (_, r) = h
        .request(
            "PUT",
            URI,
            Some(&t),
            Some(body("check_dns_servers", json!([]))),
        )
        .await;
    assert_eq!(r["data"]["check_dns_servers"], json!([]));
}
