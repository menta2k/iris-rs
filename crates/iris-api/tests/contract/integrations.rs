//! `GET /integrations` (spec 010 FR-005, FR-006).

use iris_core::IntegrationSetting;
use serde_json::{json, Value};

use crate::support::Harness;

fn find<'a>(body: &'a Value, name: &str) -> &'a Value {
    let all = body["data"].as_array().expect("a list");
    all.iter().find(|i| i["name"] == name).expect(name)
}

#[tokio::test]
async fn integrations_say_whether_they_are_real() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, body) = h
        .request("GET", "/api/v1/integrations", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");
    for name in ["mailbox", "certificates", "notifications"] {
        assert_eq!(find(&body, name)["mode"], "simulated", "{body}");
    }
    assert_eq!(
        *find(&body, "event_processors"),
        json!({ "name": "event_processors", "mode": "disabled", "reason": "not connected yet" })
    );
    let (status, _) = h.request("GET", "/api/v1/integrations", None, None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn live_integrations_name_what_is_missing() {
    let Some(h) = Harness::setup_with(|s| {
        s.integrations.mail_server_simulated = false;
        s.integrations.mailbox = IntegrationSetting::Disabled;
    })
    .await
    else {
        return;
    };
    let t = h.owner_token().await;
    let status_of = |name: &'static str| {
        let (h, t) = (&h, &t);
        async move {
            let (_, body) = h
                .request("GET", "/api/v1/integrations", Some(t), None)
                .await;
            let i = find(&body, name).clone();
            (i["mode"].clone(), i["reason"].clone())
        }
    };
    assert_eq!(status_of("mailbox").await.0, "disabled");
    let (mode, reason) = status_of("certificates").await;
    assert_eq!(
        (mode, reason),
        (json!("disabled"), json!("no ACME account configured"))
    );
    let (mode, reason) = status_of("notifications").await;
    assert_eq!(
        (mode, reason),
        (json!("disabled"), json!("no channel configured"))
    );

    h.exec(
        "INSERT INTO acme_accounts (id, email, directory_url)
            VALUES ('00000000-0000-0000-0000-000000000000', 'a@b.c', 'https://ca.example/')",
    )
    .await;
    assert_eq!(
        status_of("certificates").await.1,
        "no DNS provider configured"
    );
    h.exec("INSERT INTO dns_providers (name, driver, config_enc) VALUES ('p', 'cloudflare', 'x')")
        .await;
    assert_eq!(
        status_of("certificates").await,
        (json!("live"), json!(null))
    );

    let channel = "INSERT INTO notification_channels (name, kind, target, enabled)";
    h.exec(&format!(
        "{channel} VALUES ('off', 'email', 'a@b.c', false)"
    ))
    .await;
    assert_eq!(status_of("notifications").await.0, "disabled");
    h.exec(&format!("{channel} VALUES ('on', 'email', 'a@b.c', true)"))
        .await;
    assert_eq!(
        status_of("notifications").await,
        (json!("live"), json!(null))
    );
}
