//! Spec 021 — what each node reports about its routes. Skips without Postgres.
#![allow(clippy::unwrap_used)]

use iris_core::proxy_route::{ProxyRouteRepository, RouteCheck, RouteState};
use iris_db::PgProxyRouteRepository;
use iris_testkit::{base_database_url, TestDb};

fn check(ip: &str, endpoint: Option<&str>, state: RouteState) -> RouteCheck {
    RouteCheck {
        ip: ip.into(),
        owner_node: endpoint.map(|_| "n2".into()),
        endpoint: endpoint.map(Into::into),
        state,
        detail: "bad\0 text".into(),
        in_use: endpoint.is_some(),
    }
}

#[tokio::test]
async fn a_node_replaces_only_its_own_report() {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgProxyRouteRepository::new(db.pool().clone());
    let old = [
        check("192.0.2.1", Some("10.0.0.2:5000"), RouteState::Works),
        check("192.0.2.2", None, RouteState::NoProxy),
    ];
    repo.report("n1", &old).await.unwrap();
    repo.report("n2", &old[..1]).await.unwrap();
    let stored = repo.list().await.unwrap();
    let in_use: Vec<_> = stored.iter().map(|r| r.check.in_use).collect();
    assert_eq!(in_use, [true, false, true]);
    let new = check(
        "192.0.2.1",
        Some("10.0.0.2:5000"),
        RouteState::AddressMissing,
    );
    repo.report("n1", std::slice::from_ref(&new)).await.unwrap();

    let all = repo.list().await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!((all[0].node_id.as_str(), all[0].fresh), ("n1", true));
    assert_eq!(all[0].check.state, RouteState::AddressMissing);
    assert_eq!(all[0].check.detail, "bad text");
    assert_eq!(all[0].check.owner_node.as_deref(), Some("n2"));

    sqlx::query("UPDATE proxy_route_checks SET checked_at = now() - interval '4 minutes'")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(repo.list().await.unwrap().iter().all(|r| !r.fresh));
    repo.report("n1", &[]).await.unwrap();
    assert_eq!(repo.list().await.unwrap().len(), 1);
}
