//! T023 [US2] — persistence is idempotent, so ack-gated redelivery is
//! exactly-once (spec 002-cluster-ha, research D3): `mail_records` dedups on
//! `kumo_id`, `rspamd_filter_results` on `message_id`, and `dmarc_reports`
//! upserts on `report_id`. Requires dev Postgres; skips if unreachable.

use iris_core::dmarc_stats::DmarcFilter;
use iris_core::entity::{DmarcRecord, DmarcReport};
use iris_core::model::{Pagination, Search};
use iris_core::repo::NewMailRecord;
use iris_core::{DmarcRepository, MailRecordRepository, RspamdRepository};
use iris_db::{PgDmarcRepository, PgMailRepository, PgRspamdRepository};
use iris_testkit::{base_database_url, TestDb};

async fn storage_available() -> bool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&base_database_url())
        .await
        .map(|p| {
            drop(p);
            true
        })
        .unwrap_or(false)
}

fn mail(kumo_id: &str) -> NewMailRecord {
    NewMailRecord {
        kumo_id: kumo_id.into(),
        kind: "Delivery".into(),
        recipient: Some("a@example.com".into()),
        sender: None,
        from_header: None,
        domain: Some("example.com".into()),
        mailclass: None,
        classification: None,
        egress_source: None,
        diagnostic: None,
        response: None,
        next_attempt: None,
        occurred_at: chrono::Utc::now(),
        ..Default::default()
    }
}

#[tokio::test]
async fn mail_insert_dedups_on_kumo_id() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgMailRepository::new(db.pool().clone());

    assert!(
        repo.insert(mail("idem-1")).await.unwrap(),
        "first insert writes a row"
    );
    assert!(
        !repo.insert(mail("idem-1")).await.unwrap(),
        "redelivery is a no-op"
    );

    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM mail_records WHERE kumo_id = 'idem-1'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(n, 1, "exactly one row for a redelivered kumo_id");
}

#[tokio::test]
async fn rspamd_record_dedups_on_message_id() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgRspamdRepository::new(db.pool().clone());

    repo.record("msg-1", 2.5, "no action", serde_json::json!({}))
        .await
        .unwrap();
    repo.record("msg-1", 2.5, "no action", serde_json::json!({}))
        .await
        .unwrap(); // redelivery

    let n: i64 =
        sqlx::query_scalar("SELECT count(*) FROM rspamd_filter_results WHERE message_id = 'msg-1'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(n, 1, "exactly one verdict for a redelivered message_id");
}

#[tokio::test]
async fn dmarc_upsert_dedups_on_report_id() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgDmarcRepository::new(db.pool().clone());

    let report = DmarcReport {
        id: uuid::Uuid::nil(),
        org_name: Some("org".into()),
        report_id: Some("rep-1".into()),
        domain: Some("example.com".into()),
        date_begin: chrono::DateTime::from_timestamp(1_704_067_200, 0),
        date_end: chrono::DateTime::from_timestamp(1_704_153_600, 0),
        policy_p: Some("reject".into()),
        policy_pct: Some(100),
        received_at: chrono::Utc::now(),
        records: vec![DmarcRecord {
            source_ip: Some("198.51.100.7".into()),
            count: 3,
            disposition: Some("none".into()),
            dkim_result: Some("pass".into()),
            spf_result: Some("pass".into()),
        }],
    };
    repo.upsert_report(&report).await.unwrap();
    repo.upsert_report(&report).await.unwrap(); // redelivery

    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM dmarc_reports WHERE report_id = 'rep-1'")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(n, 1, "exactly one report for a redelivered report_id");

    // The period and the policy are kept, and the report is counted once.
    let page = repo
        .search_reports_in_domain(
            Search::new(Pagination::default(), None),
            Some("example.com"),
        )
        .await
        .unwrap();
    assert_eq!(page.items[0].policy_p.as_deref(), Some("reject"));
    assert_eq!(page.items[0].date_begin, report.date_begin);
    let other = DmarcReport {
        report_id: Some("rep-2".into()),
        org_name: Some("other".into()),
        date_begin: chrono::DateTime::from_timestamp(1_704_153_600, 0),
        records: vec![DmarcRecord {
            count: 5,
            disposition: Some("reject".into()),
            dkim_result: Some("fail".into()),
            spf_result: Some("fail".into()),
            ..report.records[0].clone()
        }],
        ..report.clone()
    };
    repo.upsert_report(&other).await.unwrap();
    let all = repo.stats(&DmarcFilter::default()).await.unwrap();
    let totals = [
        all.total_messages,
        all.dmarc_pass,
        all.spf_pass,
        all.dkim_pass,
    ];
    assert_eq!(totals, [8, 3, 3, 3]);
    let days: Vec<_> = all
        .series
        .iter()
        .map(|d| (d.name.as_str(), d.messages, d.pass))
        .collect();
    assert_eq!(days, [("2024-01-01", 3, 3), ("2024-01-02", 5, 0)]);
    let source = &all.top_sources[0];
    assert_eq!((source.total, source.pass, source.fail), (8, 3, 5));
    let labels: Vec<_> = all
        .dispositions
        .iter()
        .map(|d| (d.label.as_str(), d.count))
        .collect();
    assert_eq!(labels, [("reject", 5), ("none", 3)]);
    let one = DmarcFilter {
        reporter: Some("org".into()),
        from: chrono::DateTime::from_timestamp(1_704_000_000, 0),
        domain: Some("example.com".into()),
    };
    let one = repo.stats(&one).await.unwrap();
    assert_eq!((one.total_messages, one.dmarc_pass), (3, 3));
    assert_eq!(
        one.reporters.len(),
        2,
        "the other reporter can still be chosen"
    );
    let later = DmarcFilter {
        from: chrono::DateTime::from_timestamp(1_704_100_000, 0),
        ..DmarcFilter::default()
    };
    assert_eq!(repo.stats(&later).await.unwrap().total_messages, 5);
}
