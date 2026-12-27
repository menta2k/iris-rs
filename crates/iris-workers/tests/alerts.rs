//! Spec 015: from a condition to notifications.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{Duration, Utc};
use iris_core::alert::{
    AlertKind, AlertRule, AlertRuleSettings, Bad, Findings, NewSilence, Params, Severity,
};
use iris_core::{
    AlertConditions, AlertRepository, Destination, DomainError, DomainResult, IncidentFilter,
    IntegrationMode, IntegrationStatus, NewNotificationChannel, Notification,
    NotificationRepository, Notifier,
};
use iris_db::{PgAlertRepository, PgNotificationRepository};
use iris_secrets::Cipher;
use iris_testkit::{base_database_url, TestDb};
use iris_workers::{AlertSenderJob, AlertsJob, Job};
use uuid::Uuid;

/// Says what it is told, for every rule.
#[derive(Default)]
struct Says(Mutex<Option<Findings>>);

#[async_trait]
impl AlertConditions for Says {
    async fn find(&self, _: AlertKind, _: &Params) -> DomainResult<Findings> {
        let known = self.0.lock().unwrap().clone();
        known.ok_or_else(|| DomainError::dependency("no answer"))
    }
}

#[derive(Default)]
struct Receiver {
    got: Mutex<Vec<Notification>>,
    broken: Mutex<bool>,
}

#[async_trait]
impl Notifier for Receiver {
    fn check(&self, _: &Destination) -> DomainResult<()> {
        Ok(())
    }
    async fn send(&self, to: &Destination, n: &Notification) -> DomainResult<String> {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(to.secret.as_deref(), Some("the secret"));
        if *self.broken.lock().unwrap() {
            return Err(DomainError::upstream("no route"));
        }
        self.got.lock().unwrap().push(n.clone());
        Ok("ok".into())
    }
}

struct Env {
    db: TestDb,
    alerts: Arc<PgAlertRepository>,
    says: Arc<Says>,
    receiver: Arc<Receiver>,
    rule: AlertRule,
}

fn bad(subject: &str) -> Findings {
    Findings {
        bad: vec![Bad {
            subject: subject.into(),
            value: Some(5.0),
            text: "It is bad.".into(),
            node: Some(subject.into()),
        }],
        ..Findings::default()
    }
}

fn cipher() -> Cipher {
    Cipher::from_bytes(&[7; 32]).unwrap()
}

impl Env {
    async fn new(for_secs: i32, repeat_secs: Option<i32>) -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        let alerts = Arc::new(PgAlertRepository::new(db.pool().clone()));
        sqlx::query("DELETE FROM alert_rules")
            .execute(db.pool())
            .await
            .unwrap();
        let channel = NewNotificationChannel {
            name: "ops".into(),
            kind: "webhook".into(),
            target: "https://x.test".into(),
            config: serde_json::json!({}),
            enabled: true,
            secret_enc: Some(cipher().encrypt_str("the secret").unwrap()),
        };
        let channels = PgNotificationRepository::new(db.pool().clone());
        let channel = channels.create(&channel).await.unwrap();
        let settings = AlertRuleSettings {
            name: "Nodes".into(),
            kind: AlertKind::NodeSilent,
            params: Params::default(),
            severity: Severity::Critical,
            for_secs,
            repeat_secs,
            channels: vec![channel.id, Uuid::new_v4()],
            enabled: true,
        };
        let rule = alerts.create_rule(&settings).await.unwrap();
        Some(Self {
            db,
            alerts,
            says: Arc::default(),
            receiver: Arc::default(),
            rule,
        })
    }

    fn jobs(&self, mode: IntegrationMode) -> (AlertsJob, AlertSenderJob) {
        let channels = Arc::new(PgNotificationRepository::new(self.db.pool().clone()));
        let status = IntegrationStatus { mode, reason: None };
        let sender = AlertSenderJob::new(
            self.alerts.clone(),
            channels,
            self.receiver.clone(),
            cipher(),
            status,
        );
        (
            AlertsJob::new(self.alerts.clone(), self.says.clone()),
            sender,
        )
    }

    /// One check and one round of sending; then what was sent, as event names.
    async fn tick(&self, findings: Findings) -> Vec<String> {
        *self.says.0.lock().unwrap() = Some(findings);
        let (check, send) = self.jobs(IntegrationMode::Live);
        check.tick().await.unwrap();
        send.tick().await.unwrap();
        let sent = std::mem::take(&mut *self.receiver.got.lock().unwrap());
        sent.into_iter().map(|n| n.event).collect()
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(self.db.pool()).await.unwrap();
    }

    /// Makes everything about incidents look older.
    async fn pass(&self, secs: i32) {
        self.exec(&format!(
            "UPDATE alert_incidents SET started_at = started_at - make_interval(secs => {secs}),
                 good_since = good_since - make_interval(secs => {secs}),
                 bad_at = bad_at - make_interval(secs => {secs}),
                 last_notified_at = last_notified_at - make_interval(secs => {secs})"
        ))
        .await;
        self.exec(&format!(
            "UPDATE alert_outbox SET next_at = next_at - make_interval(secs => {secs}),
                 created_at = created_at - make_interval(secs => {secs})"
        ))
        .await;
    }

    async fn events(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT kind FROM alert_events ORDER BY id")
            .fetch_all(self.db.pool())
            .await
            .unwrap()
    }
}

const NONE: [&str; 0] = [];

#[tokio::test]
async fn one_notification_for_the_start_and_one_for_the_end() {
    let Some(e) = Env::new(60, None).await else {
        return;
    };
    let good = Findings::default;
    assert_eq!(e.tick(bad("n1")).await, NONE);
    e.pass(30).await;
    assert_eq!(e.tick(bad("n1")).await, NONE, "not long enough");
    e.pass(30).await;
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    for _ in 0..3 {
        e.pass(3_600).await;
        assert_eq!(e.tick(bad("n1")).await, NONE);
    }
    // Up and down.
    for _ in 0..5 {
        e.pass(30).await;
        assert_eq!(e.tick(good()).await, NONE);
        e.pass(30).await;
        assert_eq!(e.tick(bad("n1")).await, NONE);
    }
    assert_eq!(e.tick(good()).await, NONE);
    e.pass(100).await;
    assert_eq!(e.tick(good()).await, NONE);
    e.pass(20).await;
    assert_eq!(e.tick(good()).await, ["incident.resolved"]);
    assert_eq!(e.tick(good()).await, NONE);
    let kinds = ["opened", "notified", "resolved", "notified"];
    assert_eq!(e.events().await, kinds);

    // Again: another incident.
    e.tick(bad("n1")).await;
    e.pass(60).await;
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    let (all, total) = e
        .alerts
        .incidents(&IncidentFilter {
            limit: 10,
            ..IncidentFilter::default()
        })
        .await
        .unwrap();
    assert_eq!((all.len(), total), (2, 2));
}

#[tokio::test]
async fn a_condition_without_an_answer_changes_nothing() {
    let Some(e) = Env::new(0, None).await else {
        return;
    };
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    e.pass(1_000).await;
    let (check, _) = e.jobs(IntegrationMode::Live);
    *e.says.0.lock().unwrap() = None;
    assert!(check.tick().await.is_err(), "the worker shows the failure");
    assert_eq!(e.tick(Findings::not_known()).await, NONE);
    assert_eq!(e.alerts.summary().await.unwrap().critical, 1);
}

#[tokio::test]
async fn a_broken_channel_is_tried_again_for_an_hour_and_in_order() {
    let Some(e) = Env::new(0, None).await else {
        return;
    };
    *e.receiver.broken.lock().unwrap() = true;
    assert_eq!(e.tick(bad("n1")).await, NONE);
    assert_eq!(
        e.tick(bad("n1")).await,
        NONE,
        "it waits before the next attempt"
    );
    e.tick(Findings::default()).await;
    e.pass(130).await;
    e.tick(Findings::default()).await;
    // Over, but the start is still to be sent.
    assert_eq!(e.events().await, ["opened", "failed", "resolved"]);
    *e.receiver.broken.lock().unwrap() = false;
    e.pass(700).await;
    let sent = e.tick(Findings::default()).await;
    assert_eq!(sent, ["incident.opened", "incident.resolved"]);

    *e.receiver.broken.lock().unwrap() = true;
    e.tick(bad("n2")).await;
    e.pass(3_700).await;
    e.tick(bad("n2")).await;
    *e.receiver.broken.lock().unwrap() = false;
    e.pass(3_700).await;
    assert_eq!(e.tick(bad("n2")).await, NONE, "it was given up");
    let last: String = sqlx::query_scalar("SELECT text FROM alert_events ORDER BY id DESC LIMIT 1")
        .fetch_one(e.db.pool())
        .await
        .unwrap();
    let expected = "Gave up. The start could not be sent to ops. A test of the channel shows why.";
    assert_eq!(last, expected, "without the answer of the receiver");
}

/// SC-003
#[tokio::test]
async fn two_leaders_send_nothing_twice() {
    let Some(e) = Env::new(0, None).await else {
        return;
    };
    for findings in [bad("n1"), Findings::default(), Findings::default()] {
        *e.says.0.lock().unwrap() = Some(findings);
        let jobs: Vec<_> = (0..4).map(|_| e.jobs(IntegrationMode::Live)).collect();
        let both = jobs.iter().map(|(check, send)| async move {
            check.tick().await.unwrap();
            send.tick().await.unwrap();
        });
        futures::future::join_all(both).await;
        e.pass(130).await;
    }
    let sent: Vec<_> = e.receiver.got.lock().unwrap().clone();
    let events: Vec<_> = sent.iter().map(|n| n.event.as_str()).collect();
    assert_eq!(events, ["incident.opened", "incident.resolved"]);
    assert_ne!(sent[0].id, sent[1].id);
}

#[tokio::test]
async fn reminders_stop_when_somebody_takes_care() {
    let Some(e) = Env::new(0, Some(900)).await else {
        return;
    };
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    assert_eq!(e.tick(bad("n1")).await, NONE);
    for _ in 0..2 {
        e.pass(900).await;
        assert_eq!(e.tick(bad("n1")).await, ["incident.reminder"]);
    }
    let (open, _) = e
        .alerts
        .incidents(&IncidentFilter {
            limit: 1,
            ..IncidentFilter::default()
        })
        .await
        .unwrap();
    e.alerts
        .acknowledge(open[0].id, "kim@x.test")
        .await
        .unwrap();
    let again = e
        .alerts
        .acknowledge(open[0].id, "lee@x.test")
        .await
        .unwrap_err();
    assert!(again.message.contains("kim@x.test"));
    e.pass(900).await;
    assert_eq!(e.tick(bad("n1")).await, NONE);
    e.tick(Findings::default()).await;
    e.pass(120).await;
    assert_eq!(e.tick(Findings::default()).await, ["incident.resolved"]);
}

#[tokio::test]
async fn silences_and_maintenance() {
    let Some(e) = Env::new(0, None).await else {
        return;
    };
    let silence = |rule_id, subject: Option<&str>| NewSilence {
        rule_id,
        subject: subject.map(Into::into),
        until: Utc::now() + Duration::hours(1),
        reason: "known".into(),
    };
    e.alerts
        .silence(&silence(None, Some("other")), "kim")
        .await
        .unwrap();
    let s = e
        .alerts
        .silence(&silence(Some(e.rule.id), Some("n1")), "kim")
        .await
        .unwrap();
    assert_eq!(e.tick(bad("n1")).await, NONE);
    assert_eq!(e.events().await, ["opened", "silenced"]);
    // It ends and the problem continues.
    e.alerts.end_silence(s.id).await.unwrap();
    assert!(e.alerts.end_silence(s.id).await.is_err());
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);

    e.exec("INSERT INTO cluster_nodes (node_id, maintenance_since) VALUES ('n2', now())")
        .await;
    assert_eq!(e.tick(bad("n2")).await, NONE);
    e.pass(130).await;
    let sent = e.tick(Findings::default()).await;
    assert_eq!(sent, ["incident.resolved"], "of n1");
    // Over before the maintenance is: nobody was told of the start.
    e.pass(130).await;
    assert_eq!(e.tick(Findings::default()).await, NONE);
    assert_eq!(e.tick(bad("n2")).await, NONE);
    e.exec("UPDATE cluster_nodes SET maintenance_since = NULL")
        .await;
    assert_eq!(e.tick(bad("n2")).await, ["incident.opened"]);
}

/// The start is given up after the end was put in the outbox.
#[tokio::test]
async fn no_end_without_a_start() {
    let Some(e) = Env::new(0, None).await else {
        return;
    };
    *e.receiver.broken.lock().unwrap() = true;
    e.tick(bad("n1")).await;
    e.tick(Findings::default()).await;
    e.pass(130).await;
    e.tick(Findings::default()).await;
    e.pass(3_700).await;
    e.tick(Findings::default()).await;
    *e.receiver.broken.lock().unwrap() = false;
    e.pass(3_700).await;
    assert_eq!(e.tick(Findings::default()).await, NONE);
}

#[tokio::test]
async fn a_channel_added_later_hears_of_open_incidents() {
    let Some(e) = Env::new(0, Some(900)).await else {
        return;
    };
    let nobody = AlertRuleSettings {
        channels: vec![],
        ..e.rule.settings.clone()
    };
    let (id, all) = (e.rule.id, &e.rule.settings);
    e.alerts.update_rule(id, all, &nobody).await.unwrap();
    assert_eq!(e.tick(bad("n1")).await, NONE);
    e.pass(1_000).await;
    assert_eq!(e.tick(bad("n1")).await, NONE);
    e.alerts.update_rule(id, &nobody, all).await.unwrap();
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    assert_eq!(e.tick(bad("n1")).await, NONE);

    // Another one: only that one is told, and both of the end.
    let second = "INSERT INTO notification_channels (id, name, kind, target, secret_enc)
        SELECT '00000000-0000-0000-0000-000000000002', 'b', kind, target, secret_enc
        FROM notification_channels";
    e.exec(second).await;
    let both = AlertRuleSettings {
        channels: vec![all.channels[0], Uuid::from_u128(2)],
        ..all.clone()
    };
    e.alerts.update_rule(id, all, &both).await.unwrap();
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    e.pass(900).await;
    assert_eq!(e.tick(bad("n1")).await, ["incident.reminder"; 2]);
    e.tick(Findings::default()).await;
    e.pass(130).await;
    assert_eq!(e.tick(Findings::default()).await, ["incident.resolved"; 2]);
}

#[tokio::test]
async fn incidents_end_with_their_rule() {
    let Some(e) = Env::new(0, None).await else {
        return;
    };
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    let off = AlertRuleSettings {
        enabled: false,
        ..e.rule.settings.clone()
    };
    e.alerts
        .update_rule(e.rule.id, &e.rule.settings, &off)
        .await
        .unwrap();
    let lost = e
        .alerts
        .update_rule(e.rule.id, &e.rule.settings, &off)
        .await;
    assert!(lost.is_err(), "somebody was faster");
    assert_eq!(e.tick(bad("n1")).await, ["incident.resolved"]);
    e.alerts
        .update_rule(e.rule.id, &off, &e.rule.settings)
        .await
        .unwrap();
    assert_eq!(e.tick(bad("n1")).await, ["incident.opened"]);
    e.alerts.delete_rule(e.rule.id).await.unwrap();
    let (_, send) = e.jobs(IntegrationMode::Live);
    send.tick().await.unwrap();
    let text = e.receiver.got.lock().unwrap().remove(0).text;
    assert!(
        text.contains("The rule was deleted. Before: It is bad."),
        "{text}"
    );
    let names: Vec<String> =
        sqlx::query_scalar("SELECT rule_name FROM alert_incidents WHERE rule_id IS NULL")
            .fetch_all(e.db.pool())
            .await
            .unwrap();
    assert_eq!(names, ["Nodes", "Nodes"]);

    e.exec("UPDATE alert_incidents SET resolved_at = now() - interval '401 days' WHERE id = (SELECT min(id) FROM alert_incidents)").await;
    e.alerts.clean_up().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM alert_incidents")
        .fetch_one(e.db.pool())
        .await
        .unwrap();
    assert_eq!(left, 1);
}

#[tokio::test]
async fn without_real_sending_it_says_so() {
    for (mode, kind, text) in [
        (
            IntegrationMode::Simulated,
            "notified",
            "The start would have been sent to ops (simulated).",
        ),
        (
            IntegrationMode::Disabled,
            "failed",
            "Gave up. The start was not sent to ops: notifications are turned off.",
        ),
    ] {
        let Some(e) = Env::new(0, None).await else {
            return;
        };
        *e.says.0.lock().unwrap() = Some(bad("n1"));
        let (check, send) = e.jobs(mode);
        check.tick().await.unwrap();
        send.tick().await.unwrap();
        assert!(e.receiver.got.lock().unwrap().is_empty());
        let last: (String, String) =
            sqlx::query_as("SELECT kind, text FROM alert_events ORDER BY id DESC LIMIT 1")
                .fetch_one(e.db.pool())
                .await
                .unwrap();
        assert_eq!((last.0.as_str(), last.1.as_str()), (kind, text));
    }
}
