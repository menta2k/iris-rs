//! T003/T039 — ingest throughput of the log path against real Postgres. Ignored
//! by default: run explicitly, before and after a change, on an idle machine:
//! `cargo test --release -p iris-workers --test ingest_throughput -- --ignored --nocapture`

use std::sync::Arc;
use std::time::Instant;

use iris_db::{PgGlobalSettingsRepository, PgIngestRepository};
use iris_testkit::TestDb;
use iris_workers::{LogIngestor, SettingsProvider};
use serde_json::json;

const RECORDS: usize = 10_000;

#[tokio::test]
#[ignore = "benchmark"]
async fn ingest_ten_thousand_records() {
    let db = TestDb::new().await;
    let ingestor = LogIngestor::new(
        Arc::new(PgIngestRepository::new(db.pool().clone(), None)),
        Arc::new(SettingsProvider::new(Arc::new(
            PgGlobalSettingsRepository::new(db.pool().clone()),
        ))),
    );
    let started = Instant::now();
    for i in 0..RECORDS {
        // 2% bounces, a realistic healthy mix.
        let kind = if i % 50 == 0 { "Bounce" } else { "Delivery" };
        let rec = json!({
            "type": kind, "id": format!("tp-{i}"),
            "recipient": format!("user{i}@example.com"),
            "response": { "code": if kind == "Bounce" { 550 } else { 250 },
                          "content": "user unknown" },
        });
        assert!(ingestor.ingest(&rec).await.unwrap().inserted);
    }
    let secs = started.elapsed().as_secs_f64();
    println!(
        "THROUGHPUT {:.0} records/s ({secs:.2}s)",
        RECORDS as f64 / secs
    );
}
