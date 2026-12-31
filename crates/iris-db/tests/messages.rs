//! Spec 012: search and timeline against TimescaleDB.

use chrono::{DateTime, Duration, Utc};
use iris_core::message_event::EntryKind;
use iris_core::{
    event_key, parse_record, FeedbackRepository, IngestEffect, IngestRepository, MessageQuery,
    MessageRepository, NewDsn, NewFeedbackReport, RetentionRepository,
};
use iris_db::{
    PgFeedbackRepository, PgIngestRepository, PgMessageRepository, PgRetentionRepository,
};
use iris_testkit::{base_database_url, TestDb};
use serde_json::json;

struct Env {
    db: TestDb,
    ingest: PgIngestRepository,
    messages: PgMessageRepository,
}

impl Env {
    async fn new() -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        Some(Self {
            ingest: PgIngestRepository::new(db.pool().clone(), None),
            messages: PgMessageRepository::new(db.pool().clone()),
            db,
        })
    }

    /// As the log worker does it. True if it was new.
    async fn log(&self, id: &str, kind: &str, attempt: i64, at: DateTime<Utc>) -> bool {
        let value = json!({
            "id": id, "type": kind, "sender": "News@Our.test", "recipient": "Anna@Example.com",
            "num_attempts": attempt, "event_time": at.to_rfc3339(), "egress_source": "vmta-1",
            "response": format!("answer {attempt}"),
            "peer_address": {"name": "mx.example.com.", "addr": "192.0.2.1"},
        });
        let record = parse_record(&value).unwrap();
        if iris_core::is_final(kind) {
            let done = self.ingest.ingest_mail(record, IngestEffect::None).await;
            done.unwrap().inserted
        } else {
            let key = event_key(&value);
            self.ingest.ingest_event(record, &key).await.unwrap()
        }
    }

    async fn find(&self, change: impl FnOnce(&mut MessageQuery)) -> iris_core::MessagePage {
        let mut query = MessageQuery {
            recipient: None,
            sender: None,
            message_id: None,
            from: Utc::now() - Duration::days(7),
            to: Utc::now() + Duration::minutes(1),
            page: 1,
            page_size: 50,
            filters: Default::default(),
        };
        change(&mut query);
        self.messages
            .search(&query.checked().unwrap())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_message_is_found_by_each_term_in_any_letter_case() {
    let Some(env) = Env::new().await else { return };
    let now = Utc::now();
    env.log("m-1", "Delivery", 0, now).await;
    let found = [
        env.find(|q| q.recipient = Some("anna@example.COM".into()))
            .await,
        env.find(|q| q.sender = Some("NEWS@our.test".into())).await,
        env.find(|q| q.message_id = Some("m-1".into())).await,
    ];
    for page in found {
        assert_eq!(page.items.len(), 1);
        let m = &page.items[0];
        assert_eq!(
            (m.message_id.as_str(), m.status.as_str()),
            ("m-1", "Delivery")
        );
        assert_eq!(m.attempts, Some(1));
    }
    let none = [
        env.find(|q| q.recipient = Some("other@example.com".into()))
            .await,
        env.find(|q| {
            q.recipient = Some("anna@example.com".into());
            q.sender = Some("other@our.test".into());
        })
        .await,
        env.find(|q| {
            q.recipient = Some("anna@example.com".into());
            q.to = now - Duration::hours(1);
        })
        .await,
    ];
    for page in none {
        assert!(page.items.is_empty() && !page.has_more);
    }
}

#[tokio::test]
async fn every_event_is_shown_once_and_in_order() {
    let Some(env) = Env::new().await else { return };
    let start = Utc::now() - Duration::hours(1);
    let at = |ms: i64| start + Duration::milliseconds(ms);
    // All within one second, and stored in another order.
    assert!(env.log("m", "Delivery", 2, at(400)).await);
    assert!(env.log("m", "TransientFailure", 1, at(300)).await);
    assert!(env.log("m", "TransientFailure", 0, at(100)).await);
    assert!(env.log("m", "Reception", 0, at(0)).await);
    assert!(!env.log("m", "TransientFailure", 0, at(100)).await, "again");
    env.log("another", "Reception", 0, at(50)).await;

    let t = env.messages.timeline("m").await.unwrap().unwrap();
    let got: Vec<_> = t.events.iter().map(|e| (e.kind, e.attempt)).collect();
    assert_eq!(
        got,
        [
            (EntryKind::Reception, None),
            (EntryKind::Attempt, Some(1)),
            (EntryKind::Attempt, Some(2)),
            (EntryKind::Result, Some(3)),
        ]
    );
    assert_eq!(t.message.status, "Delivery");
    assert_eq!(t.events[1].peer.as_deref(), Some("mx.example.com"));
    assert_eq!(t.message.response.as_deref(), Some("answer 2"));
    assert!(env.messages.timeline("nothing").await.unwrap().is_none());
}

#[tokio::test]
async fn a_message_without_a_result_is_queued() {
    let Some(env) = Env::new().await else { return };
    let now = Utc::now();
    env.log("m", "Reception", 0, now - Duration::minutes(9))
        .await;
    env.log("m", "TransientFailure", 0, now - Duration::minutes(8))
        .await;
    env.log("m", "AdminRebind", 1, now - Duration::minutes(7))
        .await;
    let page = env
        .find(|q| q.recipient = Some("anna@example.com".into()))
        .await;
    let m = &page.items[0];
    assert_eq!((m.status.as_str(), m.attempts), ("Queued", Some(1)));
    // "Retry now" must not hide the delivery that follows.
    env.log("m", "Delivery", 1, now).await;
    let page = env.find(|q| q.message_id = Some("m".into())).await;
    assert_eq!(page.items[0].status, "Delivery");
}

#[tokio::test]
async fn the_result_counts_even_outside_the_searched_time() {
    let Some(env) = Env::new().await else { return };
    let now = Utc::now();
    env.log("m", "Reception", 0, now - Duration::days(3)).await;
    env.log("m", "Bounce", 4, now).await;
    let page = env
        .find(|q| {
            q.recipient = Some("anna@example.com".into());
            q.to = now - Duration::days(2);
        })
        .await;
    assert_eq!(page.items[0].status, "Bounce");
}

#[tokio::test]
async fn pages_do_not_repeat_messages() {
    let Some(env) = Env::new().await else { return };
    for i in 0..5 {
        let at = Utc::now() - Duration::minutes(i);
        env.log(&format!("m{i}"), "Reception", 0, at).await;
        env.log(&format!("m{i}"), "Delivery", 0, at).await;
    }
    let page = |n| {
        env.find(move |q| {
            q.sender = Some("news@our.test".into());
            q.page = n;
            q.page_size = 2;
        })
    };
    let mut seen = vec![];
    for (n, more) in [(1, true), (2, true), (3, false)] {
        let p = page(n).await;
        assert_eq!((p.has_more, p.truncated), (more, false), "page {n}");
        seen.extend(p.items.into_iter().map(|m| m.message_id));
    }
    assert_eq!(seen, ["m0", "m1", "m2", "m3", "m4"]);
}

/// Page 21 would be refused, so it is not offered.
#[tokio::test]
async fn the_last_allowed_page_says_that_there_is_more() {
    let Some(env) = Env::new().await else { return };
    sqlx::query(
        "INSERT INTO mail_records (occurred_at, kumo_id, type, sender)
         SELECT now() - g * interval '1 second', 'm' || g, 'Delivery', 's@our.test'
         FROM generate_series(1, 1001) g",
    )
    .execute(env.db.pool())
    .await
    .unwrap();
    for (n, want) in [(19, (true, false)), (20, (false, true))] {
        let p = env
            .find(|q| {
                q.sender = Some("s@our.test".into());
                q.page = n;
            })
            .await;
        assert_eq!((p.has_more, p.truncated), want, "page {n}");
    }
}

#[tokio::test]
async fn bounce_messages_and_complaints_belong_to_the_message() {
    let Some(env) = Env::new().await else { return };
    env.log("m", "Delivery", 0, Utc::now() - Duration::hours(1))
        .await;
    for message_id in [Some("m".to_string()), None] {
        let dsn = NewDsn {
            classification: "BadMailbox".into(),
            raw: "Received: x\nStatus: 5.1.1\nDiagnostic-Code: smtp; 550 unknown\n".into(),
            message_id: message_id.clone(),
            ..Default::default()
        };
        env.ingest
            .ingest_dsn(dsn, IngestEffect::None)
            .await
            .unwrap();
        PgFeedbackRepository::new(env.db.pool().clone())
            .record_report(NewFeedbackReport {
                feedback_type: Some("abuse".into()),
                message_id,
                ..Default::default()
            })
            .await
            .unwrap();
    }
    let t = env.messages.timeline("m").await.unwrap().unwrap();
    assert_eq!(
        t.events[1].response.as_deref(),
        Some("5.1.1 smtp; 550 unknown")
    );
    let kinds: Vec<_> = t.events.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            EntryKind::Result,
            EntryKind::BounceMessage,
            EntryKind::Complaint
        ]
    );
}

#[tokio::test]
async fn old_events_are_compressed_deleted_and_still_readable() {
    let Some(env) = Env::new().await else { return };
    for days in [60, 20, 0] {
        let at = Utc::now() - Duration::days(days);
        env.log(&format!("m{days}"), "Reception", 0, at).await;
    }
    let retention = PgRetentionRepository::new(env.db.pool().clone());
    let results = retention.run().await.unwrap();
    let r = results.iter().find(|r| r.table == "mail_events").unwrap();
    assert_eq!((r.error.as_deref(), r.dropped, r.compressed), (None, 1, 1));
    let status = |id: &'static str| {
        let messages = &env.messages;
        async move {
            messages
                .timeline(id)
                .await
                .unwrap()
                .map(|t| t.message.status)
        }
    };
    assert_eq!(status("m60").await, None);
    assert_eq!(status("m20").await.as_deref(), Some("Queued"));
}

#[tokio::test]
async fn the_estimate_follows_the_mail_of_the_last_week() {
    let Some(env) = Env::new().await else { return };
    let empty = env.messages.storage_estimate().await.unwrap();
    assert_eq!(
        (empty.messages_per_day, empty.retention_days),
        (0, Some(30))
    );
    sqlx::query("UPDATE retention_state SET confirmed_at = NULL")
        .execute(env.db.pool())
        .await
        .unwrap();
    let e = env.messages.storage_estimate().await.unwrap();
    assert_eq!(e.retention_days, None, "nothing is deleted before that");
    for i in 0..21 {
        let at = Utc::now() - Duration::hours(i * 7);
        env.log(&format!("m{i}"), "Delivery", 0, at).await;
    }
    let e = env.messages.storage_estimate().await.unwrap();
    assert_eq!(e.messages_per_day, 4, "21 in just under 6 days");
    assert_eq!(e.bytes_per_day_max, 3 * 4 * e.bytes_per_event);
}
