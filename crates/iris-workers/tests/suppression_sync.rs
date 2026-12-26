//! Spec 009 D2/D3 — the Redis lookup converges to the durable list after any
//! failure, and Redis-only suppressions are imported first. Each test uses its
//! own Redis namespace and database schema. Skips without dev services.

use std::sync::Arc;
use std::time::Duration;

use iris_core::{
    IngestEffect, IngestRepository, NewMailRecord, NewSuppression, SuppressionProjection,
    SuppressionRepository,
};
use iris_db::{PgIngestRepository, PgSuppressionRepository, PgSuppressionSync};
use iris_redis::{IrisConn, RedisHandle, SuppressionCache};
use iris_testkit::{base_database_url, test_redis_url, unique, RedisProxy, TestDb};
use iris_workers::{SuppressionSyncWorker, Worker, WorkerContext};
use redis::AsyncCommands;

struct Env {
    db: TestDb,
    ns: String,
    /// Direct connection, unaffected by the proxy.
    redis: IrisConn,
    proxy: RedisProxy,
    sync: PgSuppressionSync,
    list: PgSuppressionRepository,
    ingest: PgIngestRepository,
}

impl Env {
    async fn new() -> Option<Self> {
        let redis = iris_redis::connect(&test_redis_url()).await.ok();
        let pg = sqlx::PgPool::connect(&base_database_url()).await.is_ok();
        let (Some(redis), true) = (redis, pg) else {
            eprintln!("skipping: Postgres or Redis not reachable");
            return None;
        };
        let db = TestDb::new().await;
        let ns = unique("sync:");
        let proxy = RedisProxy::started().await;
        let cache = SuppressionCache::with_namespace(RedisHandle::single(proxy.url()), &ns);
        let pool = db.pool().clone();
        Some(Self {
            sync: PgSuppressionSync::new(pool.clone(), cache.clone()),
            list: PgSuppressionRepository::new(pool.clone(), Some(cache.clone())),
            ingest: PgIngestRepository::new(pool, Some(cache)),
            db,
            ns,
            redis,
            proxy,
        })
    }

    /// An environment whose one-time import has already been done.
    async fn imported() -> Option<Self> {
        let env = Self::new().await?;
        env.sync.sync_pending().await.unwrap();
        Some(env)
    }

    fn key(&self, address: &str) -> String {
        format!("{}suppress:{address}", self.ns)
    }

    async fn blocked(&self, address: &str) -> bool {
        self.redis.clone().exists(self.key(address)).await.unwrap()
    }

    async fn ttl(&self, address: &str) -> i64 {
        self.redis.clone().ttl(self.key(address)).await.unwrap()
    }

    async fn put_redis_only(&self, address: &str, reason: &str, ttl: Option<u64>) {
        let mut c = self.redis.clone();
        let key = self.key(address);
        match ttl {
            Some(t) => c.set_ex::<_, _, ()>(key, reason, t).await.unwrap(),
            None => c.set::<_, _, ()>(key, reason).await.unwrap(),
        }
    }

    /// Lose every key, as after a Redis restart without persistence.
    async fn wipe_redis(&self) {
        let mut c = self.redis.clone();
        let keys: Vec<String> = c.keys(format!("{}*", self.ns)).await.unwrap();
        if !keys.is_empty() {
            c.del::<_, ()>(keys).await.unwrap();
        }
    }

    async fn markers(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM suppression_cache_sync")
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }
}

fn entry(address: &str, source: &str, mailclass: &str, ttl_secs: Option<u64>) -> NewSuppression {
    NewSuppression {
        address: address.into(),
        mailclass: mailclass.into(),
        reason: "hard-bounce".into(),
        source: source.into(),
        ttl_secs,
    }
}

fn bounce(address: &str) -> NewMailRecord {
    iris_core::parse_record(&serde_json::json!({
        "type": "Bounce", "id": unique("m"), "recipient": address,
    }))
    .unwrap()
}

#[tokio::test]
async fn a_bounce_during_a_redis_outage_is_enforced_afterwards() {
    let Some(env) = Env::imported().await else {
        return;
    };
    env.proxy.stop().await;
    let addr = "outage@example.com";
    let out = env
        .ingest
        .ingest_mail(
            bounce(addr),
            IngestEffect::Suppress(entry(addr, "log", "", None)),
        )
        .await
        .expect("a Redis outage must not fail the ingest");
    assert!(out.suppressed);
    assert!(!env.blocked(addr).await);
    assert!(
        env.sync.sync_pending().await.is_err(),
        "the failure is reported"
    );
    assert_eq!(env.markers().await, 1, "still outstanding");

    env.proxy.start().await;
    // The worker, run on its own, repairs it within a few seconds.
    let worker = SuppressionSyncWorker::new(Arc::new(env.sync.clone()));
    let task = tokio::spawn(async move {
        loop {
            let _ = worker.run(&WorkerContext::detached()).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
    tokio::time::timeout(Duration::from_secs(15), async {
        while !env.blocked(addr).await || env.markers().await > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("converges after the outage");
    task.abort();
}

#[tokio::test]
async fn a_healthy_ingest_blocks_the_address_immediately() {
    let Some(env) = Env::imported().await else {
        return;
    };
    let addr = "now@example.com";
    env.ingest
        .ingest_mail(
            bounce(addr),
            IngestEffect::Suppress(entry(addr, "log", "", None)),
        )
        .await
        .unwrap();
    assert!(env.blocked(addr).await, "without waiting for the worker");
    assert_eq!(env.markers().await, 0);
}

/// kumod looks up the recipient exactly as the client wrote it.
#[tokio::test]
async fn a_bounced_address_is_blocked_in_the_spelling_that_was_used() {
    let Some(env) = Env::imported().await else {
        return;
    };
    let addr = "Dead@Example.com";
    env.ingest
        .ingest_mail(
            bounce(addr),
            IngestEffect::Suppress(entry(addr, "log", "", None)),
        )
        .await
        .unwrap();
    assert!(env.blocked(addr).await && env.blocked("dead@example.com").await);

    env.wipe_redis().await;
    env.sync.sync_pending().await.unwrap();
    assert!(env.blocked(addr).await, "also after a refill");

    let id = env.list.list(Default::default()).await.unwrap().items[0].id;
    env.list.delete(id).await.unwrap();
    assert!(!env.blocked(addr).await && !env.blocked("dead@example.com").await);
}

#[tokio::test]
async fn a_wiped_redis_is_filled_again() {
    let Some(env) = Env::imported().await else {
        return;
    };
    // More than one batch.
    sqlx::query(
        "INSERT INTO suppression_entries (address, reason, source, expires_at)
         SELECT 'u' || i || '@example.com', 'r', 'log', CASE WHEN i = 1 THEN now() - interval '1 day' END
         FROM generate_series(1, 1200) i",
    )
    .execute(env.db.pool())
    .await
    .unwrap();
    env.wipe_redis().await;

    env.sync.sync_pending().await.unwrap();
    assert!(
        !env.blocked("u1@example.com").await,
        "expired entries stay out"
    );
    for i in [2, 600, 1200] {
        assert!(env.blocked(&format!("u{i}@example.com")).await, "entry {i}");
    }
    assert_eq!(
        env.sync.sync_pending().await.unwrap(),
        0,
        "seeded only once"
    );
}

#[tokio::test]
async fn a_delete_during_an_outage_unblocks_afterwards() {
    let Some(env) = Env::imported().await else {
        return;
    };
    let addr = "Removed@Example.com";
    let e = env
        .list
        .upsert(entry(addr, "manual", "", None))
        .await
        .unwrap();
    assert!(env.blocked(addr).await && env.blocked("removed@example.com").await);

    env.proxy.stop().await;
    env.list.delete(e.id).await.unwrap();
    env.proxy.start().await;
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    env.sync.sync_pending().await.unwrap();
    assert!(!env.blocked(addr).await && !env.blocked("removed@example.com").await);
}

#[tokio::test]
async fn deleting_one_mail_class_keeps_the_address_blocked() {
    let Some(env) = Env::imported().await else {
        return;
    };
    let addr = "two@example.com";
    let a = env
        .list
        .upsert(entry(addr, "manual", "news", None))
        .await
        .unwrap();
    let b = env
        .list
        .upsert(entry(addr, "manual", "promo", Some(3_600)))
        .await
        .unwrap();
    env.list.delete(a.id).await.unwrap();
    env.sync.sync_pending().await.unwrap();
    assert!(
        env.blocked(addr).await,
        "the other class is still suppressed"
    );
    let ttl = env.ttl(addr).await;
    assert!((3_500..=3_600).contains(&ttl), "with its own expiry: {ttl}");
    env.list.delete(b.id).await.unwrap();
    env.sync.sync_pending().await.unwrap();
    assert!(!env.blocked(addr).await);
}

#[tokio::test]
async fn redis_only_suppressions_are_imported_and_stay_enforced() {
    let Some(env) = Env::new().await else { return };
    env.put_redis_only("legacy@example.com", "hard-bounce", None)
        .await;
    env.put_redis_only("timed@example.com", "hard-bounce", Some(7_200))
        .await;
    env.put_redis_only("nul@example.com", "bad\0reason", None)
        .await;
    // Known already: must keep its own source.
    sqlx::query("INSERT INTO suppression_entries (address, reason, source) VALUES ('Known@example.com','x','manual')")
        .execute(env.db.pool())
        .await
        .unwrap();
    env.put_redis_only("known@example.com", "x", None).await;

    env.sync.sync_pending().await.unwrap();

    let page = env.list.list(Default::default()).await.unwrap();
    let find = |a: &str| page.items.iter().find(|e| e.address == a);
    let legacy = find("legacy@example.com").expect("visible");
    assert_eq!(
        (legacy.source.as_str(), legacy.reason.as_str()),
        ("log-import", "hard-bounce")
    );
    assert!(legacy.expires_at.is_none());
    let left = find("timed@example.com").unwrap().expires_at.unwrap() - chrono::Utc::now();
    assert!(
        (7_100..=7_200).contains(&left.num_seconds()),
        "keeps its expiry"
    );
    assert!(find("nul@example.com").is_some());
    assert_eq!(page.total, 4, "the known address is not imported twice");
    assert!(env.blocked("legacy@example.com").await && env.blocked("timed@example.com").await);
}

#[tokio::test]
async fn nothing_is_unblocked_before_the_import_and_deletes_are_not_undone() {
    let Some(env) = Env::new().await else { return };
    // An operator removes an entry before the import has run.
    let e = env
        .list
        .upsert(entry("gone@example.com", "manual", "", None))
        .await
        .unwrap();
    assert!(
        env.blocked("gone@example.com").await,
        "adding works before the import"
    );
    env.list.delete(e.id).await.unwrap();
    assert!(
        env.blocked("gone@example.com").await,
        "no key is deleted yet"
    );

    env.sync.sync_pending().await.unwrap();
    assert!(
        !env.blocked("gone@example.com").await,
        "removed once the import is done"
    );
    assert_eq!(
        env.list.list(Default::default()).await.unwrap().total,
        0,
        "not imported back"
    );
}

#[tokio::test]
async fn the_import_is_repeated_once_a_day_later() {
    let Some(env) = Env::imported().await else {
        return;
    };
    // A node still running the old version writes to Redis only.
    env.put_redis_only("old-node@example.com", "hard-bounce", None)
        .await;
    env.sync.sync_pending().await.unwrap();
    assert_eq!(
        env.list.list(Default::default()).await.unwrap().total,
        0,
        "not yet"
    );

    let age = |hours: i32| {
        sqlx::query(
            "UPDATE suppression_import SET completed_at = now() - make_interval(hours => $1)",
        )
        .bind(hours)
        .execute(env.db.pool())
    };
    age(25).await.unwrap();
    env.sync.sync_pending().await.unwrap();
    assert_eq!(env.list.list(Default::default()).await.unwrap().total, 1);

    env.put_redis_only("later@example.com", "x", None).await;
    age(50).await.unwrap();
    env.sync.sync_pending().await.unwrap();
    assert_eq!(
        env.list.list(Default::default()).await.unwrap().total,
        1,
        "only once"
    );
}

#[tokio::test]
async fn removing_every_spelling_unblocks_every_spelling() {
    let Some(env) = Env::imported().await else {
        return;
    };
    let mut ids = Vec::new();
    for addr in ["Bob@example.com", "bob@example.com"] {
        let e = env.list.upsert(entry(addr, "manual", "", None)).await;
        ids.push(e.unwrap().id);
    }
    env.list.delete(ids[0]).await.unwrap();
    assert!(env.blocked("bob@example.com").await, "still listed");
    env.list.delete(ids[1]).await.unwrap();
    env.sync.sync_pending().await.unwrap();
    for addr in ["Bob@example.com", "bob@example.com"] {
        assert!(!env.blocked(addr).await, "{addr} is no longer listed");
    }
}

#[tokio::test]
async fn the_import_keeps_other_spellings_but_not_derived_keys() {
    let Some(env) = Env::new().await else { return };
    let add = |a: &'static str| env.list.upsert(entry(a, "manual", "", None));
    add("bob@example.com").await.unwrap();
    env.put_redis_only("Bob@example.com", "hard-bounce", None)
        .await;
    // Also writes the lowercase key, which is not an entry of its own.
    add("Ann@example.com").await.unwrap();
    // Removed before the import: neither of its keys may come back.
    let gone = add("Gone@example.com").await.unwrap();
    env.list.delete(gone.id).await.unwrap();

    env.sync.sync_pending().await.unwrap();

    let page = env.list.list(Default::default()).await.unwrap();
    let mut listed: Vec<_> = page.items.iter().map(|e| e.address.as_str()).collect();
    listed.sort_unstable();
    assert_eq!(
        listed,
        ["Ann@example.com", "Bob@example.com", "bob@example.com"]
    );
    assert!(!env.blocked("Gone@example.com").await && !env.blocked("gone@example.com").await);
}

/// One cluster node may lose its data while the others, and with them the
/// "filled" flag, survive. The flag therefore expires.
#[tokio::test]
async fn the_lookup_is_refilled_regularly() {
    let Some(env) = Env::imported().await else {
        return;
    };
    let flag = format!("{}iris:suppression:seeded", env.ns);
    let ttl: i64 = env.redis.clone().ttl(flag).await.unwrap();
    assert!((1..=3_600).contains(&ttl), "expires within an hour: {ttl}");
}

/// Against a real cluster: `SCAN` answers for one node only, so an import that
/// asks a single primary would lose most of the list. Run by
/// `tests/e2e-cluster/v6_suppression_import.sh`.
#[tokio::test]
#[ignore = "needs IRIS_TEST_REDIS_CLUSTER, a comma-separated list of seed URLs"]
async fn the_import_covers_every_primary_of_a_cluster() {
    let seeds = std::env::var("IRIS_TEST_REDIS_CLUSTER").expect("IRIS_TEST_REDIS_CLUSTER");
    let handle = RedisHandle::cluster(seeds.split(',').map(str::to_string).collect());
    let mut conn = handle.get().await.unwrap();
    let ns = unique("cluster:");
    let cache = SuppressionCache::with_namespace(handle, &ns);
    assert!(cache.nodes().await.unwrap().len() >= 3, "several primaries");
    let db = TestDb::new().await;
    let sync = PgSuppressionSync::new(db.pool().clone(), cache.clone());
    let list = PgSuppressionRepository::new(db.pool().clone(), Some(cache.clone()));

    let total = 1_500_u32;
    for i in 0..total {
        let key = format!("{ns}suppress:user{i}@example.com");
        conn.set::<_, _, ()>(key, "hard-bounce").await.unwrap();
    }
    sync.sync_pending().await.unwrap();
    let page = list.list(Default::default()).await.unwrap();
    assert_eq!(page.total, u64::from(total), "every key was imported");

    // Writes and deletes reach the right node, whichever it is.
    for entry in &page.items {
        list.delete(entry.id).await.unwrap();
    }
    sync.sync_pending().await.unwrap();
    for entry in &page.items {
        assert!(!cache.is_suppressed(&entry.address).await.unwrap());
    }

    // Losing the data of every node brings the rest of the list back.
    for i in 0..total {
        let key = format!("{ns}suppress:user{i}@example.com");
        conn.del::<_, ()>(key).await.unwrap();
    }
    conn.del::<_, ()>(format!("{ns}iris:suppression:seeded"))
        .await
        .unwrap();
    sync.sync_pending().await.unwrap();
    let kept = list.list(Default::default()).await.unwrap();
    assert!(!kept.items.is_empty());
    for entry in &kept.items {
        assert!(cache.is_suppressed(&entry.address).await.unwrap());
    }
}
