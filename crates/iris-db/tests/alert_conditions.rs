//! Every condition of an alert rule: bad, good and not known (spec 015).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use iris_core::alert::{AlertKind, Findings, Params, RateBy};
use iris_core::ip_health::{DnsStatus, ReverseDns};
use iris_core::{AlertConditions, IpHealthRepository, IpListing};
use iris_db::{PgAlertConditions, PgIpHealthRepository};
use iris_testkit::{base_database_url, TestDb};

struct Fixture {
    db: TestDb,
    conditions: PgAlertConditions,
}

fn dns() -> ReverseDns {
    ReverseDns {
        status: DnsStatus::Ok,
        name: None,
        detail: String::new(),
    }
}

impl Fixture {
    async fn new() -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        let conditions = PgAlertConditions::new(db.pool().clone());
        Some(Self { db, conditions })
    }

    async fn exec(&self, sql: &str) {
        for statement in sql.split(";\n").filter(|s| !s.trim().is_empty()) {
            let done = sqlx::query(statement).execute(self.db.pool()).await;
            assert!(done.is_ok(), "{statement}: {done:?}");
        }
    }

    async fn find(&self, kind: AlertKind, params: Params) -> Findings {
        let params = params.checked(kind).unwrap();
        self.conditions.find(kind, &params).await.unwrap()
    }

    async fn bad(&self, kind: AlertKind) -> Vec<String> {
        subjects(&self.find(kind, Params::default()).await)
    }
}

fn subjects(findings: &Findings) -> Vec<String> {
    findings.bad.iter().map(|b| b.subject.clone()).collect()
}

fn unknown(findings: &Findings) -> Vec<String> {
    let mut names: Vec<_> = findings.unknown.iter().cloned().collect();
    names.sort();
    names
}

/// n1 reports; n2 has been silent for some minutes.
const NODES: &str =
    "INSERT INTO cluster_nodes (node_id, hostname) VALUES ('n1', 'n1'), ('n2', 'n2');
    INSERT INTO worker_status (node_id, worker, state, heartbeat_at, started_at) VALUES
        ('n1', 'ok', 'running', now(), now()),
        ('n1', 'stuck', 'running', now() - interval '3 minutes', now()),
        ('n1', 'failing', 'waiting', now(), now()),
        ('n1', 'done', 'stopped', now() - interval '3 days', now()),
        ('n2', 'ok', 'running', now() - interval '3 minutes', now()),
        ('earlier-name', 'ok', 'running', now() - interval '3 days', now());
";

#[tokio::test]
async fn workers_and_nodes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    assert_eq!(
        f.find(AlertKind::WorkerStalled, Params::default()).await,
        Findings::default()
    );
    assert!(f.bad(AlertKind::NodeSilent).await.is_empty());
    f.exec(NODES).await;
    let found = f.find(AlertKind::WorkerStalled, Params::default()).await;
    assert_eq!(subjects(&found), ["stuck on n1", "failing on n1"]);
    assert_eq!(unknown(&found), ["ok on earlier-name", "ok on n2"]);
    // Between two failures it runs for some seconds.
    f.exec("UPDATE worker_status SET state = 'running', restarts = 3 WHERE worker = 'failing'")
        .await;
    let again = f.find(AlertKind::WorkerStalled, Params::default()).await;
    assert_eq!(subjects(&again), ["stuck on n1"]);
    assert!(again.unknown.contains("failing on n1"));
    assert_eq!(found.bad[0].node.as_deref(), Some("n1"));
    // One problem, not one per worker. A node of an earlier name is none.
    assert_eq!(f.bad(AlertKind::NodeSilent).await, ["n2"]);

    // Iris is there, KumoMTA is not.
    f.exec(
        "UPDATE worker_status SET heartbeat_at = now();
         INSERT INTO node_queue_state (node_id, seen_at, tried_at, error) VALUES
             ('n1', now() - interval '5 minutes', now(), 'secret'), ('n2', now(), now(), NULL),
             ('gone', NULL, now() - interval '1 day', NULL)",
    )
    .await;
    let found = f.find(AlertKind::NodeSilent, Params::default()).await;
    assert_eq!(subjects(&found), ["n1"]);
    assert!(found.bad[0].text.starts_with("Its KumoMTA does not answer"));
    assert!(!found.bad[0].text.contains("secret"));
}

#[tokio::test]
async fn configuration_and_deployments() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.exec(NODES).await;
    let kind = AlertKind::ConfigNotTaken;
    assert!(f.bad(kind).await.is_empty(), "nothing was ever applied");
    f.exec("UPDATE config_state SET checksum = 'c2', epoch = 3, version = 7")
        .await;
    let found = f.find(kind, Params::default()).await;
    assert_eq!(
        (subjects(&found), unknown(&found)),
        (vec!["n1".into()], vec!["n2".into()])
    );
    assert!(found.bad[0].text.contains("version 7"));

    f.exec(
        "INSERT INTO deployments (version, revision, soak_secs, created_by) VALUES (7, 'r', 60, 'a');
         INSERT INTO deployment_nodes (deployment_id, node_id, position, state)
             SELECT id, 'n1', 1, 'failed' FROM deployments",
    )
    .await;
    assert_eq!(f.find(kind, Params::default()).await, Findings::not_known());
    assert!(f.bad(AlertKind::DeploymentStopped).await.is_empty());
    f.exec("UPDATE deployments SET state = 'stopped'").await;
    let found = f
        .find(AlertKind::DeploymentStopped, Params::default())
        .await;
    assert_eq!(found.bad.len(), 1);
    assert!(
        found.bad[0].text.contains("version 7 stopped at n1"),
        "{found:?}"
    );

    f.exec(
        "UPDATE deployments SET state = 'cancelled';
         UPDATE cluster_nodes SET adopted_epoch = 3, adopted_checksum = 'c2'",
    )
    .await;
    assert_eq!(f.find(kind, Params::default()).await, Findings::default());
}

#[tokio::test]
async fn queues() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let size = |limit| Params {
        limit: Some(limit),
        ..Params::default()
    };
    let none = f.find(AlertKind::QueueSize, size(10.0)).await;
    assert_eq!(none, Findings::not_known(), "no node reports");
    f.exec(
        "INSERT INTO node_queue_state (node_id, seen_at, tried_at) VALUES
             ('n1', now(), now()), ('n2', now(), now()),
             ('gone', now() - interval '2 days', now() - interval '2 days');
         INSERT INTO node_queues (node_id, queue, messages, oldest_at) VALUES
             ('n1', 'a.test', 6, now() - interval '30 hours'), ('n2', 'a.test', 6, now()),
             ('n1', 'b.test', 10, now()), ('n2', 'c.test', 90, NULL),
             ('n1', 'd.test', 0, now() - interval '30 hours'),
             ('gone', 'old.test', 1000, now() - interval '2 days')",
    )
    .await;
    let found = f.find(AlertKind::QueueSize, size(10.0)).await;
    assert_eq!(subjects(&found), ["c.test", "a.test"]);
    assert_eq!((found.bad[1].value, found.incomplete), (Some(12.0), false));
    let found = f.find(AlertKind::QueueAge, Params::default()).await;
    assert_eq!(subjects(&found), ["a.test"]);
    assert!(found.bad[0].text.contains("30.0 hours"));

    // The age is not known of every queue.
    let found = f.find(AlertKind::QueueAge, Params::default()).await;
    assert_eq!(unknown(&found), ["c.test"]);

    // What is over the limit without n2 is certain, the rest is not.
    f.exec(
        "UPDATE node_queue_state SET seen_at = now() - interval '5 minutes' WHERE node_id = 'n2'",
    )
    .await;
    let found = f.find(AlertKind::QueueSize, size(8.0)).await;
    assert_eq!(
        (subjects(&found), found.incomplete),
        (vec!["b.test".into()], true)
    );
}

#[tokio::test]
async fn rates() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.exec(
        "INSERT INTO mail_stats_hourly (hour, provider, egress_source, domain, kind, count)
         SELECT date_trunc('hour', now(), 'UTC'), v.* FROM (VALUES
             ('google', 'v1', 'gmail.com', 'delivered', 850), ('google', 'v2', 'gmail.com', 'bounced', 150),
             ('google', 'v1', 'gmail.com', 'complained', 2),
             ('google', 'v1', 'gmail.com', 'deferred', 100), ('google', 'v1', 'gmail.com', 'received', 1),
             ('yahoo', 'v1', 'yahoo.com', 'bounced', 99),
             ('microsoft', 'v1', 'outlook.com', 'delivered', 1000)) v
         UNION ALL SELECT now() - interval '5 hours', 'gmx', 'v1', 'gmx.de', 'bounced', 500",
    )
    .await;
    assert_eq!(
        f.bad(AlertKind::BounceRate).await,
        ["google"],
        "few messages say little"
    );
    let found = f.find(AlertKind::BounceRate, Params::default()).await;
    assert_eq!(
        found.bad[0].text,
        "15.00% of 1000 messages were refused or expired."
    );
    let by_source = Params {
        by: Some(RateBy::Source),
        provider: Some("google".into()),
        ..Params::default()
    };
    assert_eq!(
        subjects(&f.find(AlertKind::BounceRate, by_source).await),
        ["v2"]
    );
    assert!(f.bad(AlertKind::DeferralRate).await.is_empty());
    let low = Params {
        limit: Some(5.0),
        ..Params::default()
    };
    assert_eq!(
        subjects(&f.find(AlertKind::DeferralRate, low).await),
        ["google"]
    );
    assert_eq!(f.bad(AlertKind::ComplaintRate).await, ["google"]);

    f.exec("UPDATE statistics_state SET processed_until = now() - interval '1 hour'")
        .await;
    let late = f.find(AlertKind::BounceRate, Params::default()).await;
    assert_eq!(late, Findings::not_known());
}

/// Fewer messages are no sign that a problem is over.
#[tokio::test]
async fn rates_of_few_messages_are_not_known_for_a_day() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.exec(
        "INSERT INTO mail_stats_hourly (hour, provider, egress_source, domain, kind, count)
         SELECT date_trunc('hour', now(), 'UTC') - v.ago, v.p, 'v1', 'd.test', v.k, v.n FROM (VALUES
             (interval '0', 'google', 'bounced', 99), (interval '3 hours', 'google', 'bounced', 9),
             (interval '3 hours', 'yahoo', 'bounced', 500),
             (interval '30 hours', 'gmx', 'bounced', 500),
             (interval '3 hours', 'microsoft', 'bounced', 500),
             (interval '0', 'microsoft', 'delivered', 500)) v(ago, p, k, n)",
    )
    .await;
    let found = f.find(AlertKind::BounceRate, Params::default()).await;
    assert_eq!(
        (subjects(&found), unknown(&found)),
        (vec![], vec!["google".into(), "yahoo".into()])
    );
}

#[tokio::test]
async fn certificates_domains_and_suppressions() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.exec(
        "INSERT INTO acme_certificates (domain, status, expires_at, cert_pem, key_pem) VALUES
             ('soon.test', 'active', now() + interval '3 days', 'c', 'k'),
             ('late.test', 'active', now() + interval '60 days', 'c', 'k'),
             ('over.test', 'expired', now() - interval '1 day', 'c', 'k'),
             ('new.test', 'pending', NULL, NULL, NULL);
         INSERT INTO domain_health (domain, status, results, checked_at, changed_at) VALUES
             ('bad.test', 'failing', '[{\"check\": \"spf\", \"status\": \"failing\"}, {\"check\": \"mx\", \"status\": \"ok\"}]', now(), now()),
             ('odd.test', 'unknown', '[]', now(), now()), ('ok.test', 'ok', '[]', now(), now());
         INSERT INTO suppression_entries (address, source, created_at)
             SELECT 'a' || i || '@x.test', 'log', now() - interval '3 days' FROM generate_series(1, 1680) i;
         INSERT INTO suppression_entries (address, source)
             SELECT 'i' || i || '@x.test', 'import' FROM generate_series(1, 500) i;
         INSERT INTO suppression_entries (address, source)
             SELECT 'n' || i || '@x.test', 'dsn' FROM generate_series(1, 50) i",
    )
    .await;
    assert_eq!(
        f.bad(AlertKind::CertificateExpiry).await,
        ["over.test", "soon.test"]
    );
    let found = f.find(AlertKind::DomainFailing, Params::default()).await;
    assert_eq!(
        (subjects(&found), unknown(&found)),
        (vec!["bad.test".into()], vec!["odd.test".into()])
    );
    assert_eq!(found.bad[0].text, "Failing checks: spf.");

    let kind = AlertKind::SuppressionsRising;
    assert!(
        f.bad(kind).await.is_empty(),
        "five times the average, not more"
    );
    f.exec("INSERT INTO suppression_entries (address, source) VALUES ('one@more.test', 'fbl')")
        .await;
    let found = f.find(kind, Params::default()).await;
    assert_eq!(
        found.bad[0].text,
        "51 addresses in the last hour; the average of 7 days is 10.0."
    );
}

#[tokio::test]
async fn blocklists() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let repo = PgIpHealthRepository::new(f.db.pool().clone());
    f.exec(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ('a', '192.0.2.1', 'a.test'), ('b', '192.0.2.1', 'b.test'),
             ('c', '192.0.2.2', 'c.test')",
    )
    .await;
    let later = chrono::Utc::now() + chrono::Duration::seconds(5);
    assert_eq!(
        repo.due(later, 9).await.unwrap(),
        ["192.0.2.1", "192.0.2.2"]
    );
    let answer = |list: &str, listed| IpListing {
        list: list.into(),
        listed,
        detail: String::new(),
    };
    let kind = AlertKind::IpListed;
    repo.save(
        "192.0.2.1",
        &[answer("x.test", Some(true)), answer("y.test", None)],
        &dns(),
    )
    .await
    .unwrap();
    repo.save(
        "192.0.2.2",
        &[answer("x.test", Some(false)), answer("y.test", None)],
        &dns(),
    )
    .await
    .unwrap();
    let found = f.find(kind, Params::default()).await;
    assert_eq!(
        (subjects(&found), unknown(&found)),
        (vec!["192.0.2.1".into()], vec![])
    );
    assert_eq!(found.bad[0].text, "It is on x.test.");
    assert!(repo
        .due(later - chrono::Duration::minutes(1), 9)
        .await
        .unwrap()
        .is_empty());

    // Without an answer it stays listed, since the same time.
    let since = "SELECT listed_on -> 0 ->> 'since' FROM ip_health WHERE ip = '192.0.2.1'";
    let before: String = sqlx::query_scalar(since)
        .fetch_one(f.db.pool())
        .await
        .unwrap();
    repo.save("192.0.2.1", &[answer("x.test", None)], &dns())
        .await
        .unwrap();
    assert_eq!(f.bad(kind).await, ["192.0.2.1"]);
    repo.save("192.0.2.1", &[answer("x.test", Some(true))], &dns())
        .await
        .unwrap();
    let after: String = sqlx::query_scalar(since)
        .fetch_one(f.db.pool())
        .await
        .unwrap();
    assert_eq!(before, after);
    repo.save("192.0.2.1", &[answer("x.test", Some(false))], &dns())
        .await
        .unwrap();
    assert!(f.bad(kind).await.is_empty());

    f.exec("UPDATE vmtas SET enabled = false WHERE name = 'c'")
        .await;
    repo.clean_up().await.unwrap();
    assert!(unknown(&f.find(kind, Params::default()).await).is_empty());
}

#[tokio::test]
async fn proxy_routes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let kind = AlertKind::ProxyRouteFailing;
    assert_eq!(f.find(kind, Params::default()).await, Findings::default());
    f.exec(
        "INSERT INTO cluster_nodes (node_id, hostname) VALUES ('n1', 'n1'), ('n2', 'n2');
         INSERT INTO proxy_route_checks (node_id, ip, owner_node, endpoint, state) VALUES
             ('n1', '192.0.2.2', 'n2', '10.0.0.2:5000', 'unreachable'),
             ('n1', '192.0.2.3', 'n2', '10.0.0.2:5000', 'unreachable'),
             ('n2', '192.0.2.1', 'n1', '10.0.0.1:5000', 'works'),
             ('n1', '192.0.2.4', 'n3', '', 'no_proxy'),
             ('n1', '192.0.2.1', 'n1', '', 'address_missing'),
             ('n1', '192.0.2.5', 'n4', '10.0.0.2:5000', 'unreachable');
         INSERT INTO proxy_route_checks (node_id, ip, endpoint, state, in_use) VALUES
             ('n1', '192.0.2.8', '10.0.0.8:5000', 'unreachable', false)",
    )
    .await;
    let found = f.find(kind, Params::default()).await;
    // Its own address is only a warning in Self Test.
    assert_eq!(subjects(&found), ["10.0.0.2:5000", "n3"]);
    assert_eq!(
        found.bad[0].text,
        "n1 cannot send from 3 addresses of n2, n4: the proxy there does not work for them. \
         Self Test shows more."
    );
    assert!(found.bad[1].text.contains("that node has no proxy"));
    assert!(unknown(&found).is_empty());

    // Silence is no recovery, unless the node is gone.
    f.exec(
        "UPDATE proxy_route_checks SET checked_at = now() - interval '5 minutes';
         INSERT INTO proxy_route_checks (node_id, ip, owner_node, endpoint, state, checked_at)
             VALUES ('gone', '192.0.2.9', 'n2', '10.0.0.9:5000', 'unreachable',
                     now() - interval '5 minutes')",
    )
    .await;
    let found = f.find(kind, Params::default()).await;
    assert!(found.bad.is_empty());
    assert_eq!(unknown(&found), ["10.0.0.1:5000", "10.0.0.2:5000", "n3"]);
}

#[tokio::test]
async fn database_switches_and_repairs() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let kind = AlertKind::DatabaseMoved;
    assert_eq!(f.find(kind, Params::default()).await, Findings::default());
    f.exec(
        "INSERT INTO database_switches (number, server, switched_at) VALUES
             (1, 'a:5432', now() - interval '2 hours'), (2, 'b:5432', now());
         INSERT INTO database_repairs (server, node_id, problem) VALUES
             ('a:5432', 'n1', 'no space in /var'), ('c:5432', 'n3', '')",
    )
    .await;
    let found = f.find(kind, Params::default()).await;
    assert_eq!(subjects(&found), ["switch 2", "a:5432"]);
    assert!(found.bad[0]
        .text
        .starts_with("b:5432 is the primary since "));
    assert_eq!(found.bad[1].node.as_deref(), Some("n1"));
    assert!(!found.bad[1].text.contains("/var"));
}
