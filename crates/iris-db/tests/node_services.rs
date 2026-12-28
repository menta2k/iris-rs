//! Spec 022 — what each node reports about its programs. Skips without Postgres.
#![allow(clippy::unwrap_used)]

use iris_core::node_services::{
    MtaState, NodeServices, NodeServicesRepository, PolicyUse, RestartWay,
};
use iris_db::PgNodeServicesRepository;
use iris_testkit::{base_database_url, TestDb};

#[tokio::test]
async fn a_node_replaces_its_report() {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgNodeServicesRepository::new(db.pool().clone());
    let mut state = NodeServices {
        mta: MtaState {
            installed: true,
            problem: Some("bad\0 text".into()),
            policy: PolicyUse::Other,
            restart: RestartWay::Ready,
            ..MtaState::default()
        },
        ..NodeServices::default()
    };
    repo.report("n1", &NodeServices::default()).await.unwrap();
    repo.report("n1", &state).await.unwrap();
    state.mta.problem = Some("bad text".into());
    let all = repo.list().await.unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].fresh);
    assert_eq!(all[0].state, state);

    // Of a newer version, and too old.
    sqlx::query(
        "UPDATE node_services SET checked_at = now() - interval '4 minutes',
         state = '{\"mta\": {\"policy\": \"new\", \"more\": 1}, \"other\": {}}'",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let all = repo.list().await.unwrap();
    assert!(!all[0].fresh);
    assert_eq!(all[0].state, NodeServices::default());

    sqlx::query("UPDATE node_services SET checked_at = now() - interval '2 days'")
        .execute(db.pool())
        .await
        .unwrap();
    repo.report("n2", &state).await.unwrap();
    let all = repo.list().await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].node_id, "n2");
}
