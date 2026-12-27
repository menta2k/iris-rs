//! The cleanup of a test database does not wait for what the test left open.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

use iris_testkit::{base_database_url, TestDb};
use sqlx::postgres::PgPoolOptions;

async fn left_open() {
    let options = PgPoolOptions::new().max_connections(1);
    if options.connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let mut tx = db.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE users IN ACCESS SHARE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();
    // Only queues the rollback. Nothing runs it before `db` is dropped.
    drop(tx);
}

#[test]
fn an_open_transaction_does_not_block_the_cleanup() {
    let (done, finished) = channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(left_open());
        done.send(()).unwrap();
    });
    let result = finished.recv_timeout(Duration::from_secs(60));
    assert_ne!(result, Err(RecvTimeoutError::Timeout), "the cleanup hangs");
    assert_eq!(result, Ok(()));
}
