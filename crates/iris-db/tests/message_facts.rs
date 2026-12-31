//! Spec 041 against TimescaleDB: the facts of a log record are stored with every row of
//! its message, the search finds messages by them, and nothing is made up for a
//! message that has none.

use chrono::{DateTime, Duration, Utc};
use iris_core::investigation::investigate;
use iris_core::message_filter::CodeFilter;
use iris_core::{
    event_key, parse_record, IngestEffect, IngestRepository, MessageQuery, MessageRepository,
};
use iris_db::{PgIngestRepository, PgMessageRepository};
use iris_testkit::{base_database_url, TestDb};
use serde_json::{json, Value};

struct Env {
    db: TestDb,
    ingest: PgIngestRepository,
    messages: PgMessageRepository,
}

/// One log record of a message as KumoMTA writes it with the facts switched on.
struct Mail<'a> {
    id: &'a str,
    kind: &'a str,
    attempt: i64,
    login: &'a str,
    group: &'a str,
    source: &'a str,
    code: i64,
}

impl Mail<'_> {
    fn record(&self, at: DateTime<Utc>, created: DateTime<Utc>) -> Value {
        json!({
            "id": self.id, "type": self.kind, "sender": "news@our.test",
            "recipient": "anna@example.com", "num_attempts": self.attempt,
            "event_time": at.to_rfc3339(), "created": created.to_rfc3339(),
            "egress_source": format!("vmta-{}", self.group), "nodeid": "node-a",
            "response": { "code": self.code, "content": "answer" },
            "peer_address": { "name": "mx.example.com.", "addr": "192.0.2.1" },
            "source_address": { "address": format!("{}:0", self.source) },
            "meta": {
                "received_via": "10.0.0.5:587", "received_from": "10.0.0.20:4000",
                "authn_id": self.login, "iris_group": self.group, "iris_rule": "Newsletters",
                "iris_dkim": "our.test/s1",
            },
        })
    }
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

    async fn store(&self, value: &Value) {
        let record = parse_record(value).unwrap();
        if iris_core::is_final(&record.kind) {
            let done = self.ingest.ingest_mail(record, IngestEffect::None).await;
            assert!(done.unwrap().inserted);
        } else {
            let key = event_key(value);
            assert!(self.ingest.ingest_event(record, &key).await.unwrap());
        }
    }

    async fn log(&self, mail: &Mail<'_>, minutes_ago: i64) {
        let at = Utc::now() - Duration::minutes(minutes_ago);
        self.store(&mail.record(at, Utc::now() - Duration::hours(1)))
            .await;
    }

    async fn find(&self, change: impl FnOnce(&mut MessageQuery)) -> Vec<String> {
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
        let page = self.messages.search(&query.checked().unwrap()).await;
        let mut ids: Vec<String> = page
            .unwrap()
            .items
            .into_iter()
            .map(|m| m.message_id)
            .collect();
        ids.sort();
        ids
    }

    /// A version that was applied some time ago.
    async fn version(&self, hours_ago: i64) -> i64 {
        self.version_with(hours_ago, false).await
    }

    async fn version_with(&self, hours_ago: i64, facts: bool) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO config_versions (author, revision, init_checksum, snapshot, content,
                 policy_format, epoch, created_at)
             VALUES ('test', md5(random()::text), 'i',
                     jsonb_build_object('global', jsonb_build_object('record_message_facts', $2)),
                     '', 1, 0, now() - make_interval(hours => $1))
             RETURNING version",
        )
        .bind(i32::try_from(hours_ago).unwrap())
        .bind(facts)
        .fetch_one(self.db.pool())
        .await
        .unwrap()
    }
}

const A: Mail<'static> = Mail {
    id: "m-a",
    kind: "Delivery",
    attempt: 0,
    login: "App-Mailer",
    group: "bulk",
    source: "203.0.113.7",
    code: 250,
};

/// Two messages: `m-a` delivered at once, `m-b` put off twice with 421 and then refused.
async fn two_messages(env: &Env) {
    env.log(&A, 30).await;
    let b = |kind, attempt, code| Mail {
        id: "m-b",
        kind,
        attempt,
        login: "crm",
        group: "transactional",
        source: "203.0.113.9",
        code,
    };
    env.log(&b("TransientFailure", 0, 421), 20).await;
    env.log(&b("TransientFailure", 1, 421), 10).await;
    env.log(&b("Bounce", 2, 550), 5).await;
}

#[tokio::test]
async fn each_filter_finds_its_messages() {
    let Some(env) = Env::new().await else { return };
    two_messages(&env).await;
    let (a, b, both) = (vec!["m-a".to_string()], vec!["m-b".to_string()], 2);
    assert_eq!(
        env.find(|q| q.filters.submitted_by = Some("app-mailer".into()))
            .await,
        a
    );
    assert_eq!(
        env.find(|q| q.filters.submitted_by = Some("crm".into()))
            .await,
        b
    );
    assert_eq!(
        env.find(|q| q.filters.submitted_via = Some("10.0.0.5:587".into()))
            .await
            .len(),
        both
    );
    assert_eq!(
        env.find(|q| q.filters.source_address = Some("203.0.113.9".into()))
            .await,
        b
    );
    assert_eq!(
        env.find(|q| q.filters.vmta = Some("vmta-bulk".into()))
            .await,
        a
    );
    assert_eq!(
        env.find(|q| q.filters.group = Some("transactional".into()))
            .await,
        b
    );
    assert_eq!(
        env.find(|q| q.filters.node = Some("node-a".into()))
            .await
            .len(),
        both
    );
    assert_eq!(
        env.find(|q| q.filters.provider = Some("other".into()))
            .await
            .len(),
        both
    );
    let code = |text: &str| Some(CodeFilter::parse(text).unwrap());
    assert_eq!(env.find(|q| q.filters.response_code = code("421")).await, b);
    assert_eq!(env.find(|q| q.filters.response_code = code("2xx")).await, a);
    assert_eq!(env.find(|q| q.filters.response_code = code("5xx")).await, b);
    assert_eq!(env.find(|q| q.filters.attempts_min = Some(3)).await, b);
    assert_eq!(env.find(|q| q.filters.attempts_max = Some(1)).await, a);
    assert_eq!(env.find(|q| q.filters.attempts_max = Some(2)).await, a);
    assert_eq!(
        env.find(|q| q.filters.attempts_max = Some(3)).await.len(),
        both
    );
    assert_eq!(
        env.find(|q| q.filters.attempts_min = Some(1)).await.len(),
        both
    );
    assert!(env
        .find(|q| q.filters.attempts_min = Some(4))
        .await
        .is_empty());
}

#[tokio::test]
async fn filters_narrow_each_other() {
    let Some(env) = Env::new().await else { return };
    two_messages(&env).await;
    let found = env
        .find(|q| {
            q.filters.source_address = Some("203.0.113.9".into());
            q.filters.response_code = Some(CodeFilter::Class(4));
        })
        .await;
    assert_eq!(found, ["m-b"]);
    let none = env
        .find(|q| {
            q.filters.source_address = Some("203.0.113.7".into());
            q.filters.response_code = Some(CodeFilter::Class(4));
        })
        .await;
    assert!(none.is_empty());
    let with_recipient = env
        .find(|q| {
            q.recipient = Some("anna@example.com".into());
            q.filters.group = Some("bulk".into());
        })
        .await;
    assert_eq!(with_recipient, ["m-a"]);
}

#[tokio::test]
async fn the_rows_of_a_message_carry_what_was_recorded() {
    let Some(env) = Env::new().await else { return };
    two_messages(&env).await;
    let rows = env.messages.fact_rows("m-b").await.unwrap();
    assert_eq!(rows.len(), 3);
    let known = env.messages.known().await.unwrap();
    let found = investigate("m-b", &rows, &known).unwrap();
    assert_eq!(found.message.state, "failed");
    assert_eq!(found.submission.by.as_deref(), Some("crm"));
    assert_eq!(found.submission.via.as_deref(), Some("10.0.0.5:587"));
    assert_eq!(
        found.submission.client_address.as_deref(),
        Some("10.0.0.20")
    );
    let group = found.routing.group.unwrap();
    assert!(group.name == "transactional" && !group.exists);
    assert_eq!(found.routing.source_address.as_deref(), Some("203.0.113.9"));
    assert_eq!(found.routing.rule.unwrap().name, "Newsletters");
    let dkim = found.authentication.dkim.unwrap();
    assert_eq!(dkim.domain.as_deref(), Some("our.test"));
    let codes: Vec<_> = found.delivery.attempts.iter().map(|a| a.code).collect();
    assert_eq!(codes, [Some(421), Some(421), Some(550)]);
    assert!(found.delivery.complete);
}

#[tokio::test]
async fn a_message_belongs_to_the_version_of_its_submission() {
    let Some(env) = Env::new().await else { return };
    let old = env.version(5).await;
    let new = env.version(1).await;
    let now = Utc::now();
    let before = Mail { id: "m-old", ..A };
    // Submitted under the older version, delivered after the newer one was applied.
    env.store(&before.record(now, now - Duration::hours(3)))
        .await;
    let after = Mail { id: "m-new", ..A };
    env.store(&after.record(now, now - Duration::minutes(10)))
        .await;
    let ancient = Mail {
        id: "m-ancient",
        ..A
    };
    env.store(&ancient.record(now, now - Duration::hours(9)))
        .await;

    assert_eq!(
        env.find(|q| q.filters.config_version = Some(old)).await,
        ["m-old"]
    );
    assert_eq!(
        env.find(|q| q.filters.config_version = Some(new)).await,
        ["m-new"]
    );
    let version = |rows: Vec<iris_core::investigation::FactRow>| rows[0].config_version;
    assert_eq!(
        version(env.messages.fact_rows("m-old").await.unwrap()),
        Some(old)
    );
    // No version is kept from before it: nothing is guessed.
    assert_eq!(
        version(env.messages.fact_rows("m-ancient").await.unwrap()),
        None
    );
    let known = env.messages.known().await.unwrap();
    assert!(known.kept_versions.contains(&old) && known.kept_versions.contains(&new));
}

#[tokio::test]
async fn a_record_without_facts_stores_none_and_matches_no_new_filter() {
    let Some(env) = Env::new().await else { return };
    env.version(5).await;
    let plain = json!({
        "id": "m-plain", "type": "Delivery", "sender": "news@our.test",
        "recipient": "anna@example.com", "num_attempts": 0, "egress_source": "vmta-bulk",
        "event_time": Utc::now().to_rfc3339(), "created": Utc::now().to_rfc3339(),
        "response": "250 ok",
    });
    env.store(&plain).await;
    let rows = env.messages.fact_rows("m-plain").await.unwrap();
    assert_eq!(rows[0].facts.submitted_via, None);
    assert_eq!(rows[0].facts.dkim_identity, None);
    assert_eq!(rows[0].config_version, None);
    // The code of the answer is in every record.
    assert_eq!(rows[0].facts.response_code, Some(250));
    assert!(env
        .find(|q| q.filters.group = Some("bulk".into()))
        .await
        .is_empty());
    assert_eq!(
        env.find(|q| q.filters.vmta = Some("vmta-bulk".into()))
            .await,
        ["m-plain"]
    );
    let values = env.messages.filter_values().await.unwrap();
    assert_eq!(values.facts_since, None);
}

#[tokio::test]
async fn the_choices_of_the_filters() {
    let Some(env) = Env::new().await else { return };
    let version = env.version(5).await;
    two_messages(&env).await;
    let values = env.messages.filter_values().await.unwrap();
    assert_eq!(values.nodes, ["node-a"]);
    assert_eq!(values.config_versions, [version]);
    assert!(values.providers.iter().any(|p| p == "google"));
    // No applied configuration noted the facts yet.
    assert_eq!(values.facts_since, None);
    env.version_with(2, true).await;
    env.version_with(1, true).await;
    let since = env.messages.filter_values().await.unwrap().facts_since;
    let hours = (Utc::now() - since.unwrap()).num_minutes();
    assert!((115..=125).contains(&hours), "{hours}");
}
