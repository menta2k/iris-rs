//! Spec 013: hourly statistics against TimescaleDB.

use std::time::Duration as Budget;

use chrono::{DateTime, Duration, Utc};
use iris_core::analytics::{Counts, GroupCounts};
use iris_core::{
    event_key, parse_record, AnalyticsRepository, DashboardRepository, Dimension,
    FeedbackRepository, IngestEffect, IngestRepository, NewFeedbackReport, StatsFilter,
};
use iris_db::{
    PgAnalyticsRepository, PgDashboardRepository, PgFeedbackRepository, PgIngestRepository,
};
use iris_testkit::{base_database_url, TestDb};
use serde_json::json;

const BUDGET: Budget = Budget::from_secs(20);
const GOOGLE: &str = "aspmx.l.google.com";
const OUTLOOK: &str = "x.mail.protection.outlook.com";

struct Env {
    db: TestDb,
    repo: PgAnalyticsRepository,
    next_id: std::cell::Cell<u32>,
}

impl Env {
    async fn new() -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        Some(Self {
            repo: PgAnalyticsRepository::new(db.pool().clone()),
            db,
            next_id: std::cell::Cell::new(0),
        })
    }

    /// `n` messages, as the log worker stores them. The id of the last.
    async fn log(
        &self,
        n: u32,
        kind: &str,
        server: &str,
        source: &str,
        at: DateTime<Utc>,
    ) -> String {
        let ingest = PgIngestRepository::new(self.db.pool().clone(), None);
        let mut id = String::new();
        for _ in 0..n {
            self.next_id.set(self.next_id.get() + 1);
            id = format!("m{}", self.next_id.get());
            let value = json!({
                "id": id, "type": kind, "recipient": "a@company.test", "event_time": at.to_rfc3339(),
                "egress_source": source, "site": format!("{source}->{server}@smtp_client"),
                "peer_address": { "name": server }, "response": format!("550 5.1.1 <{id}@x.test> unknown"),
            });
            let record = parse_record(&value).unwrap();
            if iris_core::is_final(kind) {
                ingest
                    .ingest_mail(record, IngestEffect::None)
                    .await
                    .unwrap();
            } else {
                ingest
                    .ingest_event(record, &event_key(&value))
                    .await
                    .unwrap();
            }
        }
        id
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(self.db.pool()).await.unwrap();
    }

    async fn groups(&self, by: Dimension, days: i64) -> Vec<GroupCounts> {
        let since = Utc::now() - Duration::days(days);
        let table = self.repo.table(by, since, &StatsFilter::default()).await;
        table.unwrap().groups
    }
}

#[tokio::test]
async fn numbers_equal_what_was_recorded() {
    let Some(env) = Env::new().await else { return };
    let now = Utc::now() - Duration::hours(2);
    env.log(9, "Delivery", GOOGLE, "v1", now).await;
    env.log(1, "Bounce", GOOGLE, "v2", now).await;
    env.log(2, "TransientFailure", GOOGLE, "v1", now).await;
    env.log(3, "Expiration", OUTLOOK, "v1", now).await;
    env.log(4, "Reception", OUTLOOK, "v1", now).await;
    env.log(5, "AdminBounce", OUTLOOK, "v1", now).await;
    env.log(5, "Delivery", OUTLOOK, "v1", now - Duration::days(8))
        .await;
    assert!(!env.repo.refresh(BUDGET).await.unwrap());

    let google = GroupCounts {
        key: "google".into(),
        counts: Counts {
            delivered: 9,
            bounced: 1,
            deferred: 2,
            attempts_since: 10,
            ..Default::default()
        },
        complaints_known: false,
    };
    let week = env.groups(Dimension::Provider, 7).await;
    assert_eq!(week[0], google);
    assert_eq!(
        (week[1].key.as_str(), week[1].counts.expired),
        ("microsoft", 3)
    );
    assert_eq!((week.len(), week[1].counts.delivered), (2, 0));
    let month = env.groups(Dimension::Provider, 30).await;
    assert_eq!(month[1].counts.delivered, 5);
    let sources = env.groups(Dimension::Source, 7).await;
    assert_eq!(
        (sources[0].key.as_str(), sources[0].counts.delivered),
        ("v1", 9)
    );
    assert_eq!(
        (sources[1].key.as_str(), sources[1].counts.bounced),
        ("v2", 1)
    );

    let only = StatsFilter {
        provider: Some("google".into()),
        source: Some("v2".into()),
    };
    let course = env
        .repo
        .timeline(now - Duration::hours(1), true, &only)
        .await
        .unwrap();
    assert_eq!(
        (
            course.len(),
            course[0].counts.bounced,
            course[0].counts.delivered
        ),
        (1, 1, 0)
    );
    let reasons = env
        .repo
        .reasons(now - Duration::hours(1), &StatsFilter::default())
        .await
        .unwrap();
    let got: Vec<_> = reasons.iter().map(|r| (r.kind, r.count)).collect();
    assert_eq!(got, [("expired", 3), ("deferred", 2), ("bounced", 1)]);
    assert_eq!(reasons[0].response, "550 5.1.1 <address> unknown");
    assert_eq!(
        env.repo
            .reasons(now - Duration::hours(1), &only)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn late_events_count_in_the_hour_they_happened() {
    let Some(env) = Env::new().await else { return };
    let then = Utc::now() - Duration::days(3);
    env.log(1, "Delivery", GOOGLE, "v", then).await;
    env.repo.refresh(BUDGET).await.unwrap();
    env.repo.refresh(BUDGET).await.unwrap();
    env.log(2, "Delivery", GOOGLE, "v", then).await;
    env.repo.refresh(BUDGET).await.unwrap();
    let since = then - Duration::hours(1);
    let course = env
        .repo
        .timeline(since, true, &StatsFilter::default())
        .await
        .unwrap();
    assert_eq!((course.len(), course[0].counts.delivered), (1, 3));
}

#[tokio::test]
async fn statistics_outlive_the_mail() {
    let Some(env) = Env::new().await else { return };
    let then = Utc::now() - Duration::days(20);
    env.log(5, "Delivery", GOOGLE, "v", then).await;
    env.repo.refresh(BUDGET).await.unwrap();
    env.exec("DELETE FROM mail_records").await;
    env.log(1, "Delivery", GOOGLE, "v", then).await;
    env.repo.refresh(BUDGET).await.unwrap();
    assert_eq!(
        env.groups(Dimension::Provider, 30).await[0]
            .counts
            .delivered,
        5
    );
    env.exec("UPDATE mail_stats_hourly SET hour = hour - interval '400 days'")
        .await;
    env.exec("DELETE FROM mail_records").await;
    env.repo.refresh(BUDGET).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM mail_stats_hourly")
        .fetch_one(env.db.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn mail_from_before_the_upgrade_is_counted_in_steps() {
    let Some(env) = Env::new().await else { return };
    env.exec(
        "INSERT INTO mail_records (occurred_at, kumo_id, type, domain, ingested_at)
         SELECT now() - g * interval '5 days', 'old' || g, 'Delivery',
                CASE WHEN g % 2 = 0 THEN 'gmail.com' ELSE 'company.test' END, NULL
         FROM generate_series(1, 100) g",
    )
    .await;
    let since = Utc::now() - Duration::days(90);
    let all = StatsFilter::default();
    let table = || env.repo.table(Dimension::Provider, since, &all);
    assert!(
        env.repo.refresh(Budget::ZERO).await.unwrap(),
        "no time for it"
    );
    let t = table().await.unwrap();
    assert!(t.groups.is_empty() && t.counted_from.is_some());
    assert!(!env.repo.refresh(BUDGET).await.unwrap());
    let t = table().await.unwrap();
    assert_eq!(t.counted_from, None);
    let got: Vec<_> = t
        .groups
        .iter()
        .map(|g| (g.key.as_str(), g.counts.delivered))
        .collect();
    assert_eq!(got, [("google", 9), ("other", 9)]);
    let counted: i64 = sqlx::query_scalar("SELECT sum(count)::bigint FROM mail_stats_hourly")
        .fetch_one(env.db.pool())
        .await
        .unwrap();
    assert_eq!(counted, 79, "nothing older than 400 days");
}

#[tokio::test]
async fn complaints_count_where_the_message_went() {
    let Some(env) = Env::new().await else { return };
    let id = env.log(1, "Delivery", OUTLOOK, "v1", Utc::now()).await;
    let feedback = PgFeedbackRepository::new(env.db.pool().clone());
    for (message_id, rcpt) in [(Some(id), "a@company.test"), (None, "<b@yahoo.com>")] {
        let report = NewFeedbackReport {
            original_rcpt: Some(rcpt.into()),
            message_id,
            verified: true,
            ..Default::default()
        };
        feedback.record_report(report).await.unwrap();
    }
    env.repo.refresh(BUDGET).await.unwrap();
    let mut got: Vec<_> = env.groups(Dimension::Provider, 1).await;
    got.sort_by(|a, b| a.key.cmp(&b.key));
    let got: Vec<_> = got
        .iter()
        .map(|g| (g.key.as_str(), g.counts.complained, g.complaints_known))
        .collect();
    assert_eq!(got, [("microsoft", 1, true), ("yahoo", 1, true)]);
    let sources = env.groups(Dimension::Source, 1).await;
    let v1 = sources.iter().find(|g| g.key == "v1").unwrap();
    assert_eq!(v1.counts.complained, 1);
}

#[tokio::test]
async fn own_routes_do_not_count() {
    let Some(env) = Env::new().await else { return };
    let value = json!({
        "id": "in", "type": "Delivery", "recipient": "x@ours.test", "size": 2048,
        "site": "v->ours.test@lua:make.iris_route_0",
    });
    PgIngestRepository::new(env.db.pool().clone(), None)
        .ingest_mail(parse_record(&value).unwrap(), IngestEffect::None)
        .await
        .unwrap();
    env.log(2, "Bounce", GOOGLE, "v", Utc::now()).await;
    env.repo.refresh(BUDGET).await.unwrap();
    assert_eq!(env.groups(Dimension::Provider, 1).await.len(), 1);

    let dashboard = PgDashboardRepository::new(env.db.pool().clone());
    let summary = dashboard.summary().await.unwrap();
    assert_eq!((summary.total_messages, summary.bounces), (2, 2));
    let stats = dashboard.stats().await.unwrap();
    let types: Vec<_> = stats
        .by_type
        .iter()
        .map(|t| (t.label.as_str(), t.count))
        .collect();
    assert_eq!(types, [("Bounce", 2)]);
    assert_eq!((stats.volume.len(), stats.volume[0].bounced), (1, 2));
    assert_eq!(
        (stats.size_histogram[0].count, stats.avg_size_bytes),
        (1, 2048)
    );
    assert_eq!(stats.size_histogram[0].label, "1–10 KB");
    let domains: Vec<_> = stats
        .top_domains
        .iter()
        .map(|d| (d.label.as_str(), d.total))
        .collect();
    assert_eq!(domains, [("company.test", 2)]);
}

#[tokio::test]
async fn only_verified_complaints_count() {
    let Some(env) = Env::new().await else { return };
    env.log(1, "Delivery", GOOGLE, "v", Utc::now()).await;
    env.exec(
        "INSERT INTO feedback_reports (feedback_type, original_rcpt, verified, raw, provider)
         VALUES ('not-spam', 'a@x.test', true, '', 'google'), ('abuse', 'a@x.test', false, '', 'google'),
                ('auth-failure', 'a@x.test', true, '', 'google')",
    )
    .await;
    env.repo.refresh(BUDGET).await.unwrap();
    let google = &env.groups(Dimension::Provider, 1).await[0];
    assert_eq!(
        (google.counts.complained, google.complaints_known),
        (0, false)
    );
    // Without a message id, the other mail of the domain shows who runs it.
    let report = NewFeedbackReport {
        feedback_type: Some("Abuse".into()),
        original_rcpt: Some("other@COMPANY.test".into()),
        verified: true,
        ..Default::default()
    };
    let feedback = PgFeedbackRepository::new(env.db.pool().clone());
    feedback.record_report(report).await.unwrap();
    env.repo.refresh(BUDGET).await.unwrap();
    assert_eq!(
        env.groups(Dimension::Provider, 1).await[0]
            .counts
            .complained,
        1
    );
}

#[tokio::test]
async fn deferrals_are_compared_with_attempts_of_the_same_time() {
    let Some(env) = Env::new().await else { return };
    let recorded = Utc::now() - Duration::days(5);
    env.log(3, "TransientFailure", GOOGLE, "v", recorded).await;
    env.log(7, "Delivery", GOOGLE, "v", recorded).await;
    env.log(50, "Delivery", GOOGLE, "v", Utc::now()).await;
    env.repo.refresh(BUDGET).await.unwrap();
    let counts = env.groups(Dimension::Provider, 30).await[0].counts;
    assert_eq!(counts.rates(true, false).deferral_rate, Some(0.3));
    assert!(counts.deferrals_partial());
}

#[tokio::test]
async fn a_kind_whose_raw_data_is_gone_stays() {
    let Some(env) = Env::new().await else { return };
    let then = Utc::now() - Duration::days(3);
    env.log(4, "TransientFailure", GOOGLE, "v", then).await;
    env.log(1, "Delivery", GOOGLE, "v", then).await;
    env.repo.refresh(BUDGET).await.unwrap();
    env.exec("DELETE FROM mail_events").await;
    env.log(9, "Delivery", GOOGLE, "v", then).await;
    env.repo.refresh(BUDGET).await.unwrap();
    let counts = env.groups(Dimension::Provider, 30).await[0].counts;
    assert_eq!((counts.deferred, counts.delivered), (4, 10));
}

#[tokio::test]
async fn mail_is_counted_per_routing_rule() {
    let Some(env) = Env::new().await else { return };
    let ingest = PgIngestRepository::new(env.db.pool().clone(), None);
    let at = Utc::now() - Duration::hours(2);
    let store = |id: &'static str, kind: &'static str, meta: serde_json::Value| {
        let ingest = &ingest;
        async move {
            let value = json!({ "id": id, "type": kind, "recipient": "a@company.test",
                "event_time": at.to_rfc3339(), "meta": meta });
            let record = parse_record(&value).unwrap();
            if iris_core::is_final(kind) {
                let done = ingest.ingest_mail(record, IngestEffect::None).await;
                done.unwrap();
            } else {
                let done = ingest.ingest_event(record, &event_key(&value)).await;
                done.unwrap();
            }
        }
    };
    store("1", "TransientFailure", json!({ "iris_rule": "News" })).await;
    store("1", "Delivery", json!({ "iris_rule": "News" })).await;
    store("2", "Bounce", json!({ "iris_rule": "News" })).await;
    store("3", "Delivery", json!({ "iris_rule": "" })).await;
    store("4", "Delivery", json!({})).await;
    env.repo.refresh(BUDGET).await.unwrap();
    // Counting again, also after the raw data is gone, changes nothing.
    env.exec("DELETE FROM mail_records WHERE kumo_id = '2'")
        .await;
    env.exec("UPDATE statistics_state SET processed_until = now() - interval '1 day'")
        .await;
    env.repo.refresh(BUDGET).await.unwrap();

    let since = Utc::now() - Duration::days(1);
    let table = env.repo.rules(since).await.unwrap();
    let found: Vec<_> = table
        .groups
        .iter()
        .map(|g| {
            let c = g.counts;
            (g.key.as_str(), c.delivered, c.bounced, c.deferred)
        })
        .collect();
    assert_eq!(found, [("News", 1, 1, 1), ("", 1, 0, 0)]);
    assert!(table.deferrals_since.is_some());

    let mail = iris_db::PgMailRepository::new(env.db.pool().clone());
    // The attempt that failed is listed with the result (spec 036).
    for (rule, ids) in [(Some("News"), vec!["1", "1"]), (Some(""), vec!["3"])] {
        let filter = iris_core::MailRecordFilter {
            routing_rule: rule.map(Into::into),
            ..Default::default()
        };
        let page = iris_core::MailRecordRepository::list(&mail, filter, Default::default());
        let page = page.await.unwrap();
        let got: Vec<_> = page.items.iter().map(|m| m.kumo_id.as_str()).collect();
        assert_eq!(got, ids);
        assert_eq!(page.items[0].routing_rule.as_deref(), rule);
    }
    let messages = iris_db::PgMessageRepository::new(env.db.pool().clone());
    let one = iris_core::MessageRepository::timeline(&messages, "1").await;
    let one = one.unwrap().unwrap().message;
    assert_eq!(one.routing_rule.as_deref(), Some("News"));
}
