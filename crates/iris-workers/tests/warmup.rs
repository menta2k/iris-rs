//! Spec 016: warm-ups move on, stop on bad signals, and KumoMTA learns the limits.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::warmup::{RateLimits, WarmupSettings, WarmupStatus, WarmupStep};
use iris_core::{
    DomainError, DomainResult, IpHealthRepository, WarmupLimits, WarmupRepository, WarmupSchedule,
};
use iris_db::{
    PgAnalyticsRepository, PgConfigStateRepository, PgIpHealthRepository, PgNodeRegistryRepository,
    PgWarmupRepository,
};
use iris_selftest::blocklist::{AddressLookup, Blocklists};
use iris_testkit::{base_database_url, FakeDns, TestDb};
use iris_workers::{IpHealthJob, Job, WarmupJob};
use uuid::Uuid;

#[derive(Default)]
struct Told {
    limits: Mutex<BTreeMap<(Uuid, String), Option<String>>>,
    down: Mutex<bool>,
}

#[async_trait]
impl WarmupLimits for Told {
    async fn set(&self, vmta: Uuid, ip: &str, limit: Option<&str>) -> DomainResult<()> {
        if *self.down.lock().unwrap() {
            return Err(DomainError::dependency("redis is down"));
        }
        let limit = limit.map(String::from);
        self.limits.lock().unwrap().insert((vmta, ip.into()), limit);
        Ok(())
    }
}

struct Env {
    db: TestDb,
    repo: Arc<PgWarmupRepository>,
    told: Arc<Told>,
    vmta: Uuid,
    schedule: Uuid,
    job: WarmupJob,
}

impl Env {
    /// An active warm-up of 50, 100 and 200 messages for the VMTA "new".
    async fn new() -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        let pool = db.pool().clone();
        let vmta: Uuid = sqlx::query_scalar(
            "INSERT INTO vmtas (name, ip_address, ehlo_domain)
             VALUES ('new', '8.8.4.4', 'new.example.com') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let repo = Arc::new(PgWarmupRepository::new(pool.clone()));
        let settings = WarmupSettings {
            vmta_id: vmta,
            plan: vec![50, 100, 200],
            auto_resume: false,
            limits: RateLimits::default(),
        };
        let draft = repo.create(&settings, "kim@example.com").await.unwrap();
        let told = Arc::new(Told::default());
        let job = WarmupJob {
            schedules: repo.clone(),
            analytics: Arc::new(PgAnalyticsRepository::new(pool.clone())),
            health: Arc::new(PgIpHealthRepository::new(pool.clone())),
            applied: Arc::new(PgConfigStateRepository::new(pool)),
            nodes: None,
            limits: told.clone(),
        };
        let env = Self {
            db,
            repo,
            told,
            vmta,
            schedule: draft.id,
            job,
        };
        let step = WarmupStep {
            next: WarmupSchedule {
                status: WarmupStatus::Active,
                warmed_ip: draft.ip.clone(),
                ..draft.clone()
            },
            event: Some(("started", String::new())),
        };
        let by = Some("kim@example.com");
        assert!(env.repo.advance(&draft, &step, by).await.unwrap().is_some());
        Some(env)
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(self.db.pool()).await.unwrap();
    }

    /// The published configuration has the warm-up.
    async fn apply(&self, shared_limits: bool) {
        self.apply_for("8.8.4.4", shared_limits).await;
    }

    async fn apply_for(&self, ip: &str, shared_limits: bool) {
        let snapshot = serde_json::json!({
            "global": { "cluster_throttles": shared_limits },
            "warmups": [{ "id": self.vmta, "name": "new", "ip": ip, "first_day": 50 }],
        });
        sqlx::query(
            "WITH v AS (INSERT INTO config_versions (author, content, init_checksum, snapshot,
                            revision, policy_format, epoch)
                        VALUES ('kim@example.com', 'x', 'x', $1, $2, 1, 0) RETURNING version)
             INSERT INTO config_state (id, content, checksum, init_checksum, version)
             SELECT 1, 'x', 'x', 'x', version FROM v
             ON CONFLICT (id) DO UPDATE SET version = EXCLUDED.version",
        )
        .bind(&snapshot)
        .bind(Uuid::new_v4().to_string())
        .execute(self.db.pool())
        .await
        .unwrap();
    }

    async fn sent(&self, kind: &str, count: i64) {
        sqlx::query(
            "INSERT INTO mail_stats_hourly (hour, provider, egress_source, domain, kind, count)
             VALUES (date_trunc('hour', now(), 'UTC'), 'google', 'new', 'gmail.com', $1, $2)",
        )
        .bind(kind)
        .bind(count)
        .execute(self.db.pool())
        .await
        .unwrap();
    }

    async fn now(&self) -> WarmupSchedule {
        self.repo.get(self.schedule).await.unwrap().unwrap()
    }

    fn limit(&self) -> Option<String> {
        self.limit_of("8.8.4.4")
    }

    fn limit_of(&self, ip: &str) -> Option<String> {
        self.told.limits.lock().unwrap()[&(self.vmta, ip.into())].clone()
    }

    async fn kinds(&self) -> Vec<String> {
        let events = self.repo.events(self.schedule, 100).await.unwrap();
        events.into_iter().rev().map(|e| e.kind).collect()
    }
}

#[tokio::test]
async fn a_warm_up_goes_through_its_plan() {
    let Some(env) = Env::new().await else {
        return;
    };
    env.job.tick().await.unwrap();
    assert_eq!(env.now().await.stage_since, None, "it is not applied yet");
    assert_eq!(env.limit().unwrap(), "48/day,max_burst=2", "it is ready");

    env.apply(false).await;
    env.job.tick().await.unwrap();
    assert!(env.now().await.stage_since.is_some());
    env.job.tick().await.unwrap();
    assert_eq!(env.now().await.stage, 0);

    for (stage, limit) in [(1, "96/day,max_burst=4"), (2, "192/day,max_burst=8")] {
        env.exec("UPDATE warmup_schedules SET stage_since = stage_since - interval '24 hours'")
            .await;
        env.job.tick().await.unwrap();
        assert_eq!(env.now().await.stage, stage);
        assert_eq!(env.limit().unwrap(), limit);
    }
    env.exec("UPDATE warmup_schedules SET stage_since = stage_since - interval '24 hours'")
        .await;
    env.job.tick().await.unwrap();
    assert_eq!(env.now().await.status, WarmupStatus::Completed);
    assert_eq!(
        env.limit(),
        None,
        "no limit, although the policy still asks"
    );
    assert_eq!(
        env.kinds().await,
        ["created", "started", "next_day", "next_day", "completed"]
    );
}

#[tokio::test]
async fn nodes_share_the_number() {
    let Some(mut env) = Env::new().await else {
        return;
    };
    let nodes = PgNodeRegistryRepository::new(env.db.pool().clone());
    env.job.nodes = Some(Arc::new(nodes));
    env.exec(
        "INSERT INTO cluster_nodes (node_id, hostname, spool_paths)
              VALUES ('a', 'a', '{\"data\": \"/d\", \"meta\": \"/m\"}'),
                     ('b', 'b', '{\"data\": \"/d\", \"meta\": \"/m\"}')",
    )
    .await;
    env.apply(false).await;
    env.job.tick().await.unwrap();
    assert_eq!(env.limit().unwrap(), "24/day,max_burst=1");
    // Nodes follow one after the other, and until then count for themselves.
    let adopts = |nodes: &'static str| {
        format!(
            "UPDATE cluster_nodes SET adopted_format = 1, adopted_snapshot = '{{\"global\": {{\"cluster_throttles\": true}}}}'
             WHERE node_id IN ({nodes})"
        )
    };
    env.apply(true).await;
    env.exec(&adopts("'a'")).await;
    env.job.tick().await.unwrap();
    assert_eq!(
        env.limit().unwrap(),
        "24/day,max_burst=1",
        "b does not share"
    );
    env.exec(&adopts("'a', 'b'")).await;
    env.job.tick().await.unwrap();
    assert_eq!(
        env.limit().unwrap(),
        "48/day,max_burst=2",
        "Redis counts for all"
    );
    env.apply(false).await;
    env.job.tick().await.unwrap();
    assert_eq!(env.limit().unwrap(), "24/day,max_burst=1");
}

#[tokio::test]
async fn bad_rates_pause_it_and_a_person_can_go_on() {
    let Some(env) = Env::new().await else {
        return;
    };
    env.apply(false).await;
    env.exec("UPDATE warmup_schedules SET stage = 2, stage_since = now()")
        .await;
    env.sent("delivered", 100).await;
    env.job.tick().await.unwrap();
    assert_eq!(env.now().await.status, WarmupStatus::Active);
    env.sent("bounced", 20).await;
    env.job.tick().await.unwrap();
    let paused = env.now().await;
    assert_eq!((paused.status, paused.stage), (WarmupStatus::Paused, 1));
    assert!(paused
        .pause_reason
        .as_ref()
        .unwrap()
        .starts_with("16.67% of 120"));
    assert_eq!(env.limit().unwrap(), "96/day,max_burst=4", "one step back");

    let now = chrono::Utc::now();
    let step = WarmupStep {
        next: iris_core::warmup::resumed(&paused, Some(now), now),
        event: Some(("resumed", String::new())),
    };
    assert!(env
        .repo
        .advance(&paused, &step, Some("kim"))
        .await
        .unwrap()
        .is_some());
    env.job.tick().await.unwrap();
    assert_eq!(env.now().await.status, WarmupStatus::Active);
    let twice = env.repo.advance(&paused, &step, Some("kim")).await.unwrap();
    assert!(twice.is_none(), "it is not paused any more");
}

#[tokio::test]
async fn a_failure_of_redis_is_reported_and_loses_nothing() {
    let Some(env) = Env::new().await else {
        return;
    };
    env.apply(false).await;
    *env.told.down.lock().unwrap() = true;
    assert!(env.job.tick().await.is_err());
    *env.told.down.lock().unwrap() = false;
    env.job.tick().await.unwrap();
    assert_eq!(env.limit().unwrap(), "48/day,max_burst=2");
}

/// Every list has every address.
#[derive(Debug)]
struct Everywhere;

#[async_trait]
impl AddressLookup for Everywhere {
    async fn addresses(&self, name: &str) -> DomainResult<Vec<std::net::IpAddr>> {
        // An address that no list may have.
        if name.starts_with("1.0.0.127") {
            return Ok(vec![]);
        }
        Ok(vec!["127.0.0.2".parse().unwrap()])
    }
}

#[tokio::test]
async fn a_listing_pauses_it_and_an_incident_is_opened() {
    let Some(env) = Env::new().await else {
        return;
    };
    env.apply(false).await;
    let dns = Arc::new(FakeDns::default());
    dns.set_reverse("8.8.4.4", "new.example.com", "8.8.4.4");
    let health = Arc::new(PgIpHealthRepository::new(env.db.pool().clone()));
    let lists = Blocklists::new(vec!["zen.example".into()], Arc::new(Everywhere));
    let checks = IpHealthJob::new(health.clone(), Arc::new(lists), dns.clone());
    checks.tick().await.unwrap();
    let known = health.list().await.unwrap().remove(0);
    let name = known.reverse_dns.unwrap();
    assert_eq!(name.name.as_deref(), Some("new.example.com"));
    assert_eq!(known.listed_on[0].zone, "zen.example");

    env.job.tick().await.unwrap();
    let paused = env.now().await;
    assert_eq!(
        paused.pause_reason.as_deref(),
        Some("It is on zen.example.")
    );

    let alerts = Arc::new(iris_db::PgAlertRepository::new(env.db.pool().clone()));
    let conditions = Arc::new(iris_db::PgAlertConditions::new(env.db.pool().clone()));
    let watch = iris_workers::AlertsJob::new(alerts, conditions);
    watch.tick().await.unwrap();
    let summary: String = sqlx::query_scalar(
        "SELECT summary FROM alert_incidents WHERE rule_name = 'Warm-up paused' AND subject = 'new'",
    )
    .fetch_one(env.db.pool())
    .await
    .unwrap();
    assert_eq!(summary, "It is on zen.example.");
}

#[tokio::test]
async fn another_address_of_the_vmta_begins_anew() {
    let Some(env) = Env::new().await else {
        return;
    };
    env.apply(false).await;
    env.exec("UPDATE warmup_schedules SET stage = 2, stage_since = now()")
        .await;
    env.job.tick().await.unwrap();
    env.exec("UPDATE vmtas SET ip_address = '8.8.8.8'").await;
    env.job.tick().await.unwrap();
    env.job.tick().await.unwrap();
    let now = env.now().await;
    assert_eq!((now.stage, now.stage_since), (0, None), "not applied yet");
    assert_eq!(env.limit_of("8.8.8.8").unwrap(), "48/day,max_burst=2");
    assert_eq!(env.limit().unwrap(), "192/day,max_burst=8", "the old one");
    env.apply_for("8.8.8.8", false).await;
    env.job.tick().await.unwrap();
    assert!(env.now().await.stage_since.is_some());
    assert_eq!(env.kinds().await, ["created", "started", "changed"]);
}
