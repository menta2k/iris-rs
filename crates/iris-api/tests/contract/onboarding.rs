//! Spec 038 — contract tests for the guided setup of a sending domain.

use serde_json::{json, Value};
use sqlx::Row;

use crate::support::Harness;

const BASE: &str = "/api/v1/onboardings";
const ONE: &str = "/api/v1/onboardings/new.example";

async fn call(h: &Harness, t: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let body = (!body.is_null()).then_some(body);
    let (status, body) = h.request(method, path, Some(t), body).await;
    (status.as_u16(), body)
}

fn step<'a>(view: &'a Value, key: &str) -> &'a Value {
    view["data"]["steps"]
        .as_array()
        .unwrap_or_else(|| panic!("steps in {view}"))
        .iter()
        .find(|s| s["key"] == key)
        .unwrap_or_else(|| panic!("{key} in {view}"))
}

fn status<'a>(view: &'a Value, key: &str) -> &'a str {
    step(view, key)["status"].as_str().unwrap()
}

/// A group with one sending IP and a listener to submit to.
async fn sending(h: &Harness) {
    h.exec("INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ('a', '192.0.2.1', 'a.example.test')")
        .await;
    h.exec("INSERT INTO vmta_groups (name) VALUES ('bulk'), ('other')")
        .await;
    // A login, so that the Allowed From list of the listener applies to what is submitted.
    let t = h.owner_token().await;
    let login = json!({ "name": "app", "username": "app", "password": "s3cret-password" });
    let (code, body) = call(h, &t, "POST", "/api/v1/injection-credentials", login).await;
    assert!(code < 300, "{body}");
    h.exec(
        "INSERT INTO vmta_group_members (group_id, vmta_id)
         SELECT g.id, v.id FROM vmta_groups g, vmtas v WHERE g.name = 'bulk'",
    )
    .await;
    h.exec("INSERT INTO listeners (name, port, require_auth, allowed_from_domains) VALUES ('in', 587, true, '{old.example}')")
        .await;
}

async fn token(h: &Harness) -> String {
    sqlx::query("SELECT test_token FROM domain_onboardings WHERE domain = 'new.example'")
        .fetch_one(h.db.pool())
        .await
        .unwrap()
        .get("test_token")
}

async fn publish_dns(h: &Harness, view: &Value) {
    let dkim = &view["data"]["dkim"];
    h.dns.set_txt(
        dkim["name"].as_str().unwrap(),
        &[dkim["value"].as_str().unwrap()],
    );
    h.dns.set_txt("new.example", &["v=spf1 ip4:192.0.2.1 -all"]);
    h.dns.set_txt("_dmarc.new.example", &["v=DMARC1; p=none"]);
    h.dns.set_mx("new.example", &["mx.new.example."]);
}

#[tokio::test]
async fn a_domain_is_started_once_and_iris_makes_its_key() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for typed in ["", "example", "a b.example", "192.0.2.1"] {
        let (status, body) = call(&h, &t, "POST", BASE, json!({ "domain": typed })).await;
        assert_eq!(status, 400, "{typed}: {body}");
    }
    let key = json!({ "domain": "new.example", "private_key": "-----BEGIN RSA PRIVATE KEY-----" });
    let (status, view) = call(&h, &t, "POST", BASE, key).await;
    assert_eq!(status, 201, "{view}");
    let data = &view["data"];
    assert_eq!(data["onboarding"]["domain"], "new.example");
    assert_eq!(data["onboarding"]["state"], "in_progress");
    assert_eq!(data["onboarding"]["created_dkim"], true);
    assert_eq!(data["steps"].as_array().unwrap().len(), 12);
    assert_eq!(status_of(&view, "dkim"), "done");
    let value = data["dkim"]["value"].as_str().unwrap();
    assert!(
        value.starts_with("v=DKIM1; k=rsa; p=") && value.len() > 200,
        "{value}"
    );
    assert!(data["dkim"]["name"]
        .as_str()
        .unwrap()
        .ends_with("._domainkey.new.example"));
    // Nothing secret is told: not the token and not the private key.
    let text = view.to_string();
    assert!(
        !text.contains(&token(&h).await) && !text.contains("PRIVATE"),
        "{text}"
    );

    let again = json!({ "domain": "https://New.Example./x", "selector": "other" });
    let (status, second) = call(&h, &t, "POST", BASE, again).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["data"]["dkim"]["selector"], data["dkim"]["selector"]);
    let (_, list) = call(&h, &t, "GET", BASE, Value::Null).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains("test_token"));
    h.assert_audit(&t, "onboarding.start", true, &["PRIVATE"])
        .await;
    let (status, _) = call(
        &h,
        &t,
        "GET",
        "/api/v1/onboardings/none.example",
        Value::Null,
    )
    .await;
    assert_eq!(status, 404);
}

fn status_of<'a>(view: &'a Value, key: &str) -> &'a str {
    status(view, key)
}

#[tokio::test]
async fn the_steps_follow_what_is_there_until_the_domain_is_active() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    sending(&h).await;
    let (_, view) = call(&h, &t, "POST", BASE, json!({ "domain": "new.example" })).await;
    assert_eq!(status(&view, "verify"), "missing", "{view}");
    assert_eq!(status(&view, "group"), "missing");
    // The SPF record to publish names the addresses the mail leaves from.
    let spf = &view["data"]["records"][1];
    assert_eq!(spf["value"], "v=spf1 ip4:192.0.2.1 ~all", "{spf}");
    publish_dns(&h, &view).await;
    let (_, view) = call(&h, &t, "GET", ONE, Value::Null).await;
    assert_eq!(status(&view, "verify"), "done", "{}", step(&view, "verify"));
    assert_eq!(status(&view, "dmarc"), "done", "{}", step(&view, "dmarc"));
    let records = view["data"]["records"].as_array().unwrap();
    assert_eq!(records.len(), 3, "{records:?}");
    assert!(records.iter().all(|r| r["status"] == "ok"), "{records:?}");
    assert_eq!(records[0]["value"], view["data"]["dkim"]["value"]);

    for wrong in [
        json!({ "pool": "none" }),
        json!({ "test_recipient": "not an address" }),
        json!({ "skipped": ["verify"] }),
        json!({ "listeners": ["00000000-0000-0000-0000-000000000001"] }),
    ] {
        let (status, body) = call(&h, &t, "PATCH", ONE, wrong.clone()).await;
        assert_eq!(status, 400, "{wrong}: {body}");
    }
    let listener: uuid::Uuid = sqlx::query_scalar("SELECT id FROM listeners")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    let choice =
        json!({ "pool": "bulk", "listeners": [listener], "test_recipient": "me@example.org" });
    let (code, view) = call(&h, &t, "PATCH", ONE, choice).await;
    assert_eq!(code, 200, "{view}");
    assert_eq!(status(&view, "group"), "done", "{}", step(&view, "group"));
    assert_eq!(
        status(&view, "routing"),
        "done",
        "{}",
        step(&view, "routing")
    );
    assert_eq!(
        status(&view, "simulation"),
        "done",
        "{}",
        step(&view, "simulation")
    );
    let rule = sqlx::query("SELECT * FROM routing_rules")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert!(!rule.get::<bool, _>("enabled"));
    assert_eq!(rule.get::<String, _>("egress_pool"), "bulk");

    // The full simulation is shown without the token.
    let (code, sim) = call(&h, &t, "POST", &format!("{ONE}/simulate"), Value::Null).await;
    assert_eq!(code, 200, "{sim}");
    assert_eq!(sim["data"]["result"]["pool"], "bulk");
    let secret = token(&h).await;
    let hash = iris_core::onboarding::token_hash(&secret);
    assert!(
        !sim.to_string().contains(&secret) && !sim.to_string().contains(&hash),
        "{sim}"
    );
    // The rendered policy has the hash only, and lets the test through the Allowed From list.
    let (code, preview) = call(&h, &t, "GET", "/api/v1/kumo-config/preview", Value::Null).await;
    assert_eq!(code, 200);
    let policy = preview.to_string();
    assert!(policy.contains(&hash) && !policy.contains(&secret));
    assert!(policy.contains("X-Iris-Onboarding") && policy.contains("not iris_setup"));

    // A test needs the applied configuration, and activation a delivered test.
    let (code, body) = call(&h, &t, "POST", &format!("{ONE}/test"), Value::Null).await;
    assert_eq!(
        (code, body["error"]["code"].as_str()),
        (409, Some("APPLY_FIRST")),
        "{body}"
    );
    let (code, body) = call(&h, &t, "POST", &format!("{ONE}/activate"), Value::Null).await;
    assert_eq!(
        (code, body["error"]["code"].as_str()),
        (409, Some("STEPS_MISSING")),
        "{body}"
    );
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Send test message"),
        "{body}"
    );

    let (code, body) = call(&h, &t, "POST", "/api/v1/kumo-config/apply", Value::Null).await;
    assert_eq!(code, 200, "{body}");
    let (code, sent) = call(&h, &t, "POST", &format!("{ONE}/test"), Value::Null).await;
    assert_eq!(code, 202, "{sent}");
    let sender = sent["data"]["sender"].as_str().unwrap().to_string();
    assert!(sender.starts_with("onboarding-") && sender.ends_with("@new.example"));
    let (_, view) = call(&h, &t, "GET", ONE, Value::Null).await;
    assert_eq!(
        (status(&view, "test"), status(&view, "delivery")),
        ("done", "unknown")
    );

    sqlx::query(
        "INSERT INTO mail_records (kumo_id, type, sender, recipient, response, egress_source)
         VALUES ('k1', 'Delivery', $1, 'me@example.org', '250 2.0.0 ok', 'a')",
    )
    .bind(&sender)
    .execute(h.db.pool())
    .await
    .unwrap();
    let (_, tests) = call(&h, &t, "GET", &format!("{ONE}/tests"), Value::Null).await;
    assert_eq!(tests["data"][0]["fate"]["status"], "delivered", "{tests}");
    assert_eq!(tests["data"][0]["fate"]["source"], "a");

    let (code, view) = call(&h, &t, "POST", &format!("{ONE}/activate"), Value::Null).await;
    assert_eq!(code, 200, "{view}");
    assert_eq!(view["data"]["onboarding"]["state"], "active");
    assert_eq!(view["data"]["listeners"], json!(["in"]));
    assert_eq!(view["data"]["pending_changes"], true);
    assert_eq!(status(&view, "activate"), "done");
    let on: bool = sqlx::query_scalar("SELECT enabled FROM routing_rules")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert!(on);
    h.assert_audit(&t, "onboarding.activate", true, &[]).await;
    let (code, body) = call(&h, &t, "DELETE", ONE, json!({ "remove": ["rule"] })).await;
    assert_eq!(code, 409, "an active domain is not abandoned: {body}");
    // After activation nothing of the test route is left in the policy.
    let (_, preview) = call(&h, &t, "GET", "/api/v1/kumo-config/preview", Value::Null).await;
    assert!(!preview.to_string().contains("X-Iris-Onboarding"));
    // The rule is an ordinary one on the routing page.
    let (_, rules) = call(&h, &t, "GET", "/api/v1/routing-rules", Value::Null).await;
    assert_eq!(rules["data"][0]["match_type"], "sender_domain", "{rules}");
    assert_eq!(rules["data"][0]["match_sender_domain"], "new.example");
}

#[tokio::test]
async fn each_step_needs_the_right_of_what_it_changes() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    sending(&h).await;
    call(&h, &owner, "POST", BASE, json!({ "domain": "new.example" })).await;
    let reader = h.token_with("dkim:read").await;
    let (code, _) = call(&h, &reader, "GET", ONE, Value::Null).await;
    assert_eq!(code, 200);
    for (method, path, body) in [
        ("POST", BASE.to_string(), json!({ "domain": "b.example" })),
        ("PATCH", ONE.to_string(), json!({ "pool": "bulk" })),
        ("POST", format!("{ONE}/test"), Value::Null),
        ("POST", format!("{ONE}/activate"), Value::Null),
        ("POST", format!("{ONE}/simulate"), Value::Null),
        ("GET", format!("{ONE}/tests"), Value::Null),
        ("DELETE", ONE.to_string(), Value::Null),
    ] {
        let (code, body) = call(&h, &reader, method, &path, body).await;
        assert_eq!(code, 403, "{method} {path}: {body}");
    }
    let nobody = h.token_with("mail:read").await;
    let (code, _) = call(&h, &nobody, "GET", BASE, Value::Null).await;
    assert_eq!(code, 403);
}

#[tokio::test]
async fn abandoning_removes_only_what_the_wizard_made_and_what_is_named() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    sending(&h).await;
    call(&h, &t, "POST", BASE, json!({ "domain": "new.example" })).await;
    call(&h, &t, "PATCH", ONE, json!({ "pool": "bulk" })).await;
    let (code, body) = call(&h, &t, "DELETE", ONE, json!({ "remove": ["group"] })).await;
    assert_eq!(code, 400, "{body}");
    let (code, body) = call(&h, &t, "DELETE", ONE, json!({ "remove": ["rule", "dkim"] })).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["data"]["removed"], json!(["rule", "dkim"]));
    let rules: i64 = sqlx::query_scalar("SELECT count(*) FROM routing_rules")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    let signing: bool = sqlx::query_scalar("SELECT enabled FROM dkim_domains")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert_eq!((rules, signing), (0, false));
    let (_, view) = call(&h, &t, "GET", ONE, Value::Null).await;
    assert_eq!(view["data"]["onboarding"]["state"], "abandoned");
    let (code, body) = call(&h, &t, "PATCH", ONE, json!({ "pool": "other" })).await;
    assert_eq!(code, 409, "{body}");
    // The group and the listener were there before and stay.
    let groups: i64 = sqlx::query_scalar("SELECT count(*) FROM vmta_groups")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert_eq!(groups, 2);
    // Started again, the key that exists is used and not counted as made by the wizard.
    let (code, view) = call(&h, &t, "POST", BASE, json!({ "domain": "new.example" })).await;
    assert_eq!(code, 201, "{view}");
    assert_eq!(view["data"]["onboarding"]["created_dkim"], true);
    assert_eq!(
        view["data"]["dkim"]["enabled"], true,
        "the key is switched on again"
    );
}
