//! Spec 018 US4/US5 — contract tests for domain checks and DKIM key rotation.

use serde_json::{json, Value};

use crate::support::Harness;

const API: &str = "/api/v1";

async fn call(h: &Harness, t: &str, method: &str, path: &str) -> (u16, Value) {
    let body = (method == "POST").then(|| json!({}));
    let uri = format!("{API}{path}");
    let (status, body) = h.request(method, &uri, Some(t), body).await;
    (status.as_u16(), body)
}

async fn add_domain(h: &Harness, t: &str, domain: &str) -> (String, String) {
    let body = json!({ "domain": domain, "selector": "k1" });
    let uri = format!("{API}/dkim-domains");
    let (status, made) = h.request("POST", &uri, Some(t), Some(body)).await;
    assert_eq!(status.as_u16(), 201, "{made}");
    let field = |name: &str| made["data"][name].as_str().unwrap().to_string();
    (field("id"), field("txt_record"))
}

fn result<'a>(health: &'a Value, check: &str) -> &'a Value {
    let all = health["results"].as_array().unwrap();
    all.iter().find(|r| r["check"] == check).unwrap()
}

#[tokio::test]
async fn domains_are_checked_and_changes_recorded() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (_, record) = add_domain(&h, &t, "Mail.Example.test").await;

    let (status, body) = call(&h, &t, "GET", "/domains/health").await;
    let domain = &body["data"][0];
    assert_eq!(
        (status, &domain["status"], &domain["checked_at"]),
        (200, &json!("unknown"), &Value::Null)
    );

    let check = "/domains/mail.example.test/check";
    let (status, body) = call(&h, &t, "POST", check).await;
    let health = &body["data"];
    assert_eq!(
        (status, &health["status"]),
        (200, &json!("failing")),
        "{body}"
    );
    let dkim = result(health, "dkim");
    assert_eq!(
        dkim["expected"],
        json!({ "name": "k1._domainkey.mail.example.test", "value": record })
    );
    assert_eq!(result(health, "dmarc")["status"], "warning");
    assert_eq!(
        result(health, "dmarc")["expected"]["name"],
        "_dmarc.mail.example.test"
    );

    h.dns.set_txt("k1._domainkey.mail.example.test", &[&record]);
    h.dns.set_txt("mail.example.test", &["v=spf1 -all"]);
    h.dns.set_txt("_dmarc.example.test", &["v=DMARC1; p=none"]);
    h.dns.set_mx("mail.example.test", &["mx.example.test."]);
    let (_, body) = call(&h, &t, "POST", check).await;
    assert_eq!(body["data"]["status"], "ok", "{body}");
    assert_eq!(result(&body["data"], "dkim")["expected"], Value::Null);

    // Silence is no change, and what was known stays visible.
    h.dns.set_down(true);
    let (_, body) = call(&h, &t, "POST", check).await;
    assert_eq!(body["data"]["status"], "ok", "{body}");
    let dkim = result(&body["data"], "dkim");
    assert_eq!(
        (&dkim["status"], &dkim["last_known"]),
        (&json!("unknown"), &json!("ok"))
    );

    let changes = "/domains/mail.example.test/health/changes";
    let (_, body) = call(&h, &t, "GET", changes).await;
    let list = body["data"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{body}");
    assert_eq!(
        (&list[0]["from_status"], &list[0]["to_status"]),
        (&json!("failing"), &json!("ok"))
    );

    let (status, _) = call(&h, &t, "POST", "/domains/other.test/check").await;
    assert_eq!(status, 404);
    let reader = h.token_with("dkim:read").await;
    assert_eq!(call(&h, &reader, "GET", "/domains/health").await.0, 200);
    assert_eq!(call(&h, &reader, "POST", check).await.0, 403);
    let other = h.token_with("mail:read").await;
    assert_eq!(call(&h, &other, "GET", "/domains/health").await.0, 403);
    assert_eq!(call(&h, &other, "GET", changes).await.0, 403);
}

#[tokio::test]
async fn a_key_is_replaced_only_when_published() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (id, old_record) = add_domain(&h, &t, "rotate.test").await;
    let rotation = format!("/dkim-domains/{id}/rotation");
    let switch = format!("{rotation}/switch");
    assert_eq!(call(&h, &t, "POST", &switch).await.0, 404, "not started");

    for bad in ["../../etc/x", "a b", "K1"] {
        let uri = format!("{API}{rotation}");
        let body = json!({ "selector": bad });
        let (status, _) = h.request("POST", &uri, Some(&t), Some(body)).await;
        assert!(matches!(status.as_u16(), 400 | 409), "{bad}: {status}");
    }
    let (status, made) = call(&h, &t, "POST", &rotation).await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(made["data"]["state"], "pending");
    let name = made["data"]["record"]["name"].as_str().unwrap().to_string();
    let value = made["data"]["record"]["value"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(value, old_record);
    assert_eq!(call(&h, &t, "POST", &rotation).await.0, 409, "only one");

    // Neither missing nor another key nor no answer lets it be used.
    let (status, body) = call(&h, &t, "POST", &switch).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (409, &json!("NOT_PUBLISHED")),
        "{body}"
    );
    h.dns.set_txt(&name, &[&old_record]);
    assert_eq!(call(&h, &t, "POST", &switch).await.0, 409);
    h.dns.set_txt(&name, &[&value, &old_record]);
    assert_eq!(call(&h, &t, "POST", &switch).await.0, 409, "two keys");
    h.dns.set_down(true);
    assert_eq!(call(&h, &t, "POST", &switch).await.0, 503);
    h.dns.set_down(false);
    let (_, body) = call(&h, &t, "GET", "/dkim-domains").await;
    assert_eq!(body["data"][0]["selector"], "k1", "still the old one");

    h.dns.set_txt(&name, &[&value]);
    let (status, body) = call(&h, &t, "POST", &switch).await;
    assert_eq!(
        (status, &body["data"]["state"]),
        (200, &json!("switched")),
        "{body}"
    );
    assert_eq!(body["data"]["old_record_name"], "k1._domainkey.rotate.test");
    assert!(body["data"]["removable_at"].is_string());
    let (_, body) = call(&h, &t, "GET", "/dkim-domains").await;
    assert_eq!(body["data"][0]["txt_record"], json!(value));
    assert_eq!(call(&h, &t, "POST", &switch).await.0, 409, "once");
    assert_eq!(
        call(&h, &t, "POST", &rotation).await.0,
        409,
        "the old key is kept"
    );

    // Deleting the old key early, then forgetting the rotation.
    assert_eq!(call(&h, &t, "DELETE", &rotation).await.0, 204);
    let kept: Option<String> = sqlx::query_scalar("SELECT private_key FROM dkim_rotations")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert_eq!(kept, None);
    assert_eq!(call(&h, &t, "DELETE", &rotation).await.0, 204);
    assert_eq!(call(&h, &t, "DELETE", &rotation).await.0, 404);

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_entries WHERE action LIKE 'dkim.%' ORDER BY occurred_at",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "dkim.create",
            "dkim.rotation_start",
            "dkim.rotation_switch",
            "dkim.rotation_end",
            "dkim.rotation_end"
        ]
    );
}

#[tokio::test]
async fn rotation_needs_permission_and_shows_no_private_key() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (id, _) = add_domain(&h, &t, "secret.test").await;
    let rotation = format!("/dkim-domains/{id}/rotation");
    let reader = h.token_with("dkim:read").await;
    assert_eq!(call(&h, &reader, "POST", &rotation).await.0, 403);
    let (_, made) = call(&h, &t, "POST", &rotation).await;
    assert_eq!(
        call(&h, &reader, "POST", &format!("{rotation}/switch"))
            .await
            .0,
        403
    );
    assert_eq!(call(&h, &reader, "DELETE", &rotation).await.0, 403);

    let secrets: Vec<String> = sqlx::query_scalar(
        "SELECT private_key FROM dkim_rotations UNION ALL SELECT private_key FROM dkim_domains",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    let audit: String = sqlx::query_scalar("SELECT string_agg(a::text, ' ') FROM audit_entries a")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    let mut shown = made.to_string() + &audit;
    for path in ["/dkim-domains", "/domains/health"] {
        shown += &call(&h, &t, "GET", path).await.1.to_string();
    }
    assert!(!shown.contains("PRIVATE KEY"));
    for secret in secrets {
        assert!(!secret.contains("PRIVATE KEY"), "stored encrypted");
        assert!(!shown.contains(&secret));
    }
}

#[tokio::test]
async fn private_keys_can_be_imported() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let uri = format!("{API}/dkim-domains");
    let key = iris_secrets::generate_dkim_key().unwrap();
    let body = json!({ "domain": "moved.test", "selector": "old", "private_key": key.private_pem });
    let (status, made) = h.request("POST", &uri, Some(&t), Some(body.clone())).await;
    assert_eq!(status.as_u16(), 201, "{made}");
    assert_eq!(made["data"]["txt_record"], key.txt_record());
    let id = made["data"]["id"].as_str().unwrap();

    // For a domain that has a key already.
    let other = iris_secrets::generate_dkim_key().unwrap();
    let rotation = format!("{uri}/{id}/rotation");
    let next = json!({ "selector": "next", "private_key": other.private_pem });
    let (status, started) = h.request("POST", &rotation, Some(&t), Some(next)).await;
    assert_eq!(status.as_u16(), 201, "{started}");
    assert_eq!(
        started["data"]["record"],
        json!({ "name": "next._domainkey.moved.test", "value": other.txt_record() })
    );

    let stored: String = sqlx::query_scalar("SELECT private_key FROM dkim_domains")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert!(!stored.contains("PRIVATE KEY"), "stored encrypted");
    let details: Vec<String> = sqlx::query_scalar(
        "SELECT a::text FROM audit_entries a WHERE action LIKE 'dkim.%' ORDER BY occurred_at",
    )
    .fetch_all(h.db.pool())
    .await
    .unwrap();
    assert_eq!(details.len(), 2);
    let secret_line = key.private_pem.lines().nth(1).unwrap();
    for text in details
        .iter()
        .chain([&made.to_string(), &started.to_string()])
    {
        assert!(!text.contains("PRIVATE KEY") && !text.contains(secret_line));
    }
    assert!(details.iter().all(|d| d.contains("imported")));

    let broken = json!({ "domain": "b.test", "private_key": key.private_pem[..400] });
    let (status, body) = h.request("POST", &uri, Some(&t), Some(broken)).await;
    assert_eq!(status.as_u16(), 400);
    assert!(!body.to_string().contains(secret_line), "{body}");
}
