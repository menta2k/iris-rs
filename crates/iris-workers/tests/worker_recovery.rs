//! Spec 009 US2 — the stream workers survive any start order and any outage
//! without losing or duplicating an event. Real Redis (behind a proxy that can
//! be stopped) and real Postgres; skips without them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{
    DomainError, DomainResult, IngestEffect, IngestOutcome, IngestRepository, NewDsn, NewMailRecord,
};
use iris_db::PgIngestRepository;
use iris_redis::{IrisConn, RedisHandle, StreamProducer};
use iris_testkit::{base_database_url, test_redis_url, unique, FakeSettings, RedisProxy, TestDb};
use iris_workers::{
    DsnIngestor, DsnWorker, LogIngestor, LogStreamWorker, SettingsProvider, StreamSource,
    Supervisor, TracingSink,
};
use redis::AsyncCommands;
use tokio::task::JoinHandle;

fn settings() -> Arc<SettingsProvider> {
    Arc::new(SettingsProvider::new(Arc::new(FakeSettings::new(
        Default::default(),
    ))))
}

const SECRET: &str = "recovery-test-verp-secret";
const LEN: usize = iris_core::VERP_DEFAULT_HMAC_LEN;

/// Recipient of records that always fail, for a reason not known as permanent.
const POISON: &str = "poison@example.com";

/// Postgres that can be "stopped".
struct Switchable {
    repo: PgIngestRepository,
    down: AtomicBool,
}

impl Switchable {
    fn check(&self) -> DomainResult<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(DomainError::dependency("postgres unreachable"));
        }
        Ok(())
    }
}

#[async_trait]
impl IngestRepository for Switchable {
    async fn message_recipient(&self, message_id: &str) -> DomainResult<Option<String>> {
        self.check()?;
        self.repo.message_recipient(message_id).await
    }
    async fn ingest_mail(&self, r: NewMailRecord, s: IngestEffect) -> DomainResult<IngestOutcome> {
        self.check()?;
        if r.recipient.as_deref() == Some(POISON) {
            return Err(DomainError::dependency("unexpected"));
        }
        self.repo.ingest_mail(r, s).await
    }
    async fn ingest_event(&self, r: NewMailRecord, key: &str) -> DomainResult<bool> {
        self.check()?;
        self.repo.ingest_event(r, key).await
    }
    async fn ingest_attempt(
        &self,
        r: NewMailRecord,
        key: &str,
        s: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        self.check()?;
        self.repo.ingest_attempt(r, key, s).await
    }
    async fn ingest_dsn(&self, d: NewDsn, s: IngestEffect) -> DomainResult<IngestOutcome> {
        self.check()?;
        self.repo.ingest_dsn(d, s).await
    }
}

struct Env {
    db: TestDb,
    repo: Arc<Switchable>,
    proxy: RedisProxy,
    /// Direct connection, unaffected by the proxy.
    redis: IrisConn,
    stream: String,
}

impl Env {
    async fn new(proxy: RedisProxy) -> Option<Self> {
        let redis = iris_redis::connect(&test_redis_url()).await.ok();
        let pg = sqlx::PgPool::connect(&base_database_url()).await.is_ok();
        let (Some(redis), true) = (redis, pg) else {
            eprintln!("skipping: Postgres or Redis not reachable");
            return None;
        };
        let db = TestDb::new().await;
        let repo = Arc::new(Switchable {
            repo: PgIngestRepository::new(db.pool().clone(), None),
            down: AtomicBool::new(false),
        });
        Some(Self {
            db,
            repo,
            proxy,
            redis,
            stream: unique("iris.test.recovery"),
        })
    }

    fn source(&self) -> StreamSource {
        StreamSource {
            redis: RedisHandle::single(self.proxy.url()),
            stream: self.stream.clone(),
            group: "iris".into(),
            consumer: "node-1".into(),
            // Entries left behind are picked up quickly to keep the test short.
            reclaim_after: Duration::from_millis(300),
        }
    }

    fn supervisor() -> Supervisor {
        Supervisor::new(Arc::new(TracingSink), Duration::from_millis(100))
    }

    fn start_log_worker(&self) -> JoinHandle<()> {
        let ingestor = LogIngestor::new(self.repo.clone(), settings());
        Self::supervisor().spawn(Arc::new(LogStreamWorker::new(self.source(), ingestor)))
    }

    fn start_dsn_worker(&self, record_wait: Duration) -> JoinHandle<()> {
        let ingestor = DsnIngestor::new(self.repo.clone(), settings())
            .with_verp_secret(SECRET, LEN)
            .with_record_wait(record_wait);
        Self::supervisor().spawn(Arc::new(DsnWorker::new(self.source(), ingestor)))
    }

    async fn produce(&self, fields: &[(&str, &str)]) {
        StreamProducer::new(self.redis.clone(), &self.stream)
            .produce(fields)
            .await
            .unwrap();
    }

    /// A bounce message for the message `id`.
    async fn bounce(&self, id: &str) {
        let path = iris_core::encode_verp_return_path(id, SECRET.as_bytes(), "b.test", LEN);
        let raw = "Status: 5.1.1\r\nDiagnostic-Code: smtp; 550 5.1.1 user unknown\r\n";
        self.produce(&[("verp", &path), ("raw", raw)]).await;
    }

    /// Store the message `id` in Mail Logs, as sent to joe@example.com.
    async fn log(&self, id: &str) {
        let rec =
            serde_json::json!({ "type": "Delivery", "id": id, "recipient": "joe@example.com" });
        let rec = iris_core::parse_record(&rec).unwrap();
        self.repo
            .repo
            .ingest_mail(rec, IngestEffect::None)
            .await
            .unwrap();
    }

    async fn deliver(&self, id: &str) {
        let rec = serde_json::json!({ "type": "Delivery", "id": id, "recipient": "a@b.c" });
        self.produce(&[("record", &rec.to_string())]).await;
    }

    async fn rows(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }

    /// Wait until `table` holds `want` rows and every entry is acknowledged.
    async fn settles_at(&self, table: &str, want: i64) {
        let settled = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let pending = iris_redis::streams::pending_count(&self.redis, &self.stream, "iris");
                if self.rows(table).await == want && pending.await.unwrap_or(1) == 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        if settled.await.is_err() {
            panic!(
                "expected {want} rows in {table}, found {}",
                self.rows(table).await
            );
        }
    }

    async fn dead_letters(&self) -> i64 {
        self.redis
            .clone()
            .xlen(format!("{}.deadletter", self.stream))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_worker_started_before_redis_catches_up() {
    let Some(env) = Env::new(RedisProxy::stopped().await).await else {
        return;
    };
    let worker = env.start_log_worker();
    env.deliver("early-1").await; // produced before the worker ever connected
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(env.rows("mail_records").await, 0);
    env.proxy.start().await;
    env.settles_at("mail_records", 1).await;
    worker.abort();
}

#[tokio::test]
async fn a_redis_restart_and_a_wipe_do_not_stop_the_worker() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    let worker = env.start_log_worker();
    env.deliver("r-1").await;
    env.settles_at("mail_records", 1).await;

    env.proxy.stop().await;
    env.deliver("r-2").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    env.proxy.start().await;
    env.settles_at("mail_records", 2).await;

    // The stream and its consumer group are gone, as after losing Redis data.
    env.redis.clone().del::<_, ()>(&env.stream).await.unwrap();
    env.deliver("r-3").await;
    env.settles_at("mail_records", 3).await;
    worker.abort();
}

#[tokio::test]
async fn a_database_outage_loses_and_duplicates_nothing() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    let worker = env.start_log_worker();
    env.repo.down.store(true, Ordering::SeqCst);
    for i in 0..150 {
        env.deliver(&format!("d-{i}")).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(env.rows("mail_records").await, 0);
    env.repo.down.store(false, Ordering::SeqCst);
    env.settles_at("mail_records", 150).await;
    assert_eq!(env.dead_letters().await, 0);
    worker.abort();
}

#[tokio::test]
async fn a_dsn_is_retried_after_a_temporary_failure_and_stored_once() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    env.repo.down.store(true, Ordering::SeqCst);
    env.log("m-1").await;
    let worker = env.start_dsn_worker(Duration::from_secs(60));
    env.bounce("m-1").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    env.repo.down.store(false, Ordering::SeqCst);
    env.settles_at("dsn_messages", 1).await;
    assert_eq!(env.rows("suppression_entries").await, 1);

    // The same entry again, as if the worker died before acknowledging it.
    let ids: Vec<String> = sqlx::query_scalar("SELECT stream_id FROM dsn_messages")
        .fetch_all(env.db.pool())
        .await
        .unwrap();
    let again = NewDsn {
        stream_id: Some(ids[0].clone()),
        ..Default::default()
    };
    assert!(
        !env.repo
            .ingest_dsn(again, IngestEffect::None)
            .await
            .unwrap()
            .inserted
    );
    worker.abort();
}

/// After an outage both streams have a backlog, and nothing says that the log is
/// processed first.
#[tokio::test]
async fn a_bounce_waits_for_the_record_of_its_message() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    let worker = env.start_dsn_worker(Duration::from_secs(60));
    env.bounce("late").await;
    env.log("other").await;
    env.bounce("other").await; // not held up by the one before it
    tokio::time::timeout(Duration::from_secs(10), async {
        while env.rows("suppression_entries").await == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the second bounce is processed");
    assert_eq!(env.rows("dsn_messages").await, 1);
    sqlx::query("DELETE FROM suppression_entries")
        .execute(env.db.pool())
        .await
        .unwrap();

    env.log("late").await;
    env.settles_at("dsn_messages", 2).await;
    assert_eq!(env.rows("suppression_entries").await, 1);
    worker.abort();
}

#[tokio::test]
async fn a_bounce_does_not_wait_for_ever() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    let worker = env.start_dsn_worker(Duration::from_secs(1));
    env.bounce("purged").await;
    env.settles_at("dsn_messages", 1).await;
    assert_eq!(env.rows("suppression_entries").await, 0);
    worker.abort();
}

#[tokio::test]
async fn entries_that_can_never_succeed_are_set_aside() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    let worker = env.start_log_worker();
    env.produce(&[("record", r#"{"type":"Delivery"}"#)]).await; // no id
    env.produce(&[("record", "{not json")]).await;
    env.produce(&[("other", "x")]).await; // no record
    env.produce(&[(
        "record",
        r#"{"type":"Delivery","id":"nul","sender":"a\u0000b"}"#,
    )])
    .await;
    env.deliver("good").await;
    env.settles_at("mail_records", 1).await;
    assert_eq!(env.dead_letters().await, 4);
    worker.abort();
}

#[tokio::test]
async fn an_entry_is_kept_when_it_cannot_be_set_aside() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    // Occupy the dead-letter name with something that is not a stream.
    let name = format!("{}.deadletter", env.stream);
    env.redis.clone().set::<_, _, ()>(&name, "x").await.unwrap();
    let worker = env.start_log_worker();
    env.produce(&[("record", "{not json")]).await;
    env.deliver("next").await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while env.rows("mail_records").await == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the bad entry does not block the next one");
    let pending = iris_redis::streams::pending_count(&env.redis, &env.stream, "iris");
    assert_eq!(pending.await.unwrap(), 1, "not lost");

    env.redis.clone().del::<_, ()>(&name).await.unwrap();
    env.settles_at("mail_records", 1).await;
    assert_eq!(env.dead_letters().await, 1);
    worker.abort();
}

/// Entries that keep failing are always first in line when they are delivered
/// again; what comes after them must still be processed.
#[tokio::test]
async fn failing_entries_do_not_block_the_ones_behind_them() {
    let Some(env) = Env::new(RedisProxy::started().await).await else {
        return;
    };
    for i in 0..5 {
        let rec =
            serde_json::json!({ "type": "Delivery", "id": format!("p-{i}"), "recipient": POISON });
        env.produce(&[("record", &rec.to_string())]).await;
    }
    env.deliver("behind").await;
    let worker = env.start_log_worker();
    tokio::time::timeout(Duration::from_secs(10), async {
        while env.rows("mail_records").await == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the good entry is stored");
    worker.abort();
}
