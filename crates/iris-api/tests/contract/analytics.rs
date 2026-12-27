//! Spec 013 — `/analytics` and the dashboard numbers.

use crate::support::Harness;

const URI: &str = "/api/v1/analytics";

async fn seeded() -> Option<(Harness, String)> {
    let h = Harness::setup().await?;
    let t = h.owner_token().await;
    h.exec(
        "INSERT INTO mail_stats_hourly (hour, provider, egress_source, domain, kind, count)
         VALUES (date_trunc('hour', now(), 'UTC'), 'google', 'v1', 'gmail.com', 'delivered', 90),
                (date_trunc('hour', now(), 'UTC'), 'google', 'v2', 'gmail.com', 'bounced', 10),
                (date_trunc('hour', now(), 'UTC'), 'yahoo', 'v1', 'aol.com', 'delivered', 1)",
    )
    .await;
    Some((h, t))
}

#[tokio::test]
async fn providers_have_rates_and_unknown_is_null() {
    let Some((h, t)) = seeded().await else { return };
    let (status, r) = h
        .request(
            "GET",
            &format!("{URI}/providers?period=24h"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200, "{r}");
    let google = &r["data"]["rows"][0];
    assert_eq!(
        (&google["provider"], &google["name"]),
        (&"google".into(), &"Google".into())
    );
    assert_eq!(google["delivery_rate"], 0.9);
    assert_eq!(google["bounce_rate"], 0.1);
    assert!(google["deferral_rate"].is_null() && google["complaint_rate"].is_null());
    assert_eq!(
        (&google["few"], &r["data"]["rows"][1]["few"]),
        (&false.into(), &true.into())
    );
    assert_eq!(r["data"]["total"]["delivered"], 91);
    assert!(r["data"]["deferrals_since"].is_null() && r["data"]["updated_at"].is_string());

    let (_, r) = h
        .request(
            "GET",
            &format!("{URI}/sources?provider=google"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(r["data"]["rows"][0]["source"], "v1");
    assert_eq!(r["data"]["rows"][1]["bounce_rate"], 1.0);
    let (_, r) = h
        .request("GET", &format!("{URI}/timeline?source=v2"), Some(&t), None)
        .await;
    assert_eq!(r["data"][0]["bounced"], 10);
}

#[tokio::test]
async fn unknown_values_and_missing_permissions_are_refused() {
    let Some((h, _)) = seeded().await else { return };
    let t = h.token_with("dashboard:read").await;
    for (query, want) in [
        ("providers?period=1y", 400),
        ("sources?provider=nobody", 400),
        ("sources?provider=internal", 400),
        ("timeline?source=%00", 400),
        ("timeline?source=x'--", 200),
        ("reasons", 403),
    ] {
        let uri = format!("{URI}/{query}");
        assert_eq!(
            h.request("GET", &uri, Some(&t), None).await.0,
            want,
            "{query}"
        );
    }
    let uri = format!("{URI}/providers");
    assert_eq!(h.request("GET", &uri, None, None).await.0, 401);
}

/// It counted a table that nothing fills.
#[tokio::test]
async fn the_dashboard_counts_bounces() {
    let Some((h, t)) = seeded().await else { return };
    let (_, r) = h
        .request("GET", "/api/v1/dashboard/summary", Some(&t), None)
        .await;
    assert_eq!(r["data"]["bounces"], 10);
    assert_eq!(r["data"]["total_messages"], 101);
}

#[tokio::test]
async fn reasons_are_without_addresses() {
    let Some((h, t)) = seeded().await else { return };
    h.exec(
        "INSERT INTO mail_records (kumo_id, type, provider, response)
         SELECT 'm' || g, 'Bounce', 'google', '550 5.1.1 <u' || g || '@gmail.com> unknown'
         FROM generate_series(1, 3) g",
    )
    .await;
    let (status, r) = h
        .request(
            "GET",
            &format!("{URI}/reasons?provider=google"),
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(r["data"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["data"][0]["count"], 3);
}
