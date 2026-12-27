//! Spec 018 US1/US2 — searching the suppression list, explaining an entry, and taking over
//! another list. Requires dev Postgres; skips if unreachable.

use chrono::{Duration, Utc};
use iris_core::suppression_import::ImportRow;
use iris_core::suppression_list::ImportCounts;
use iris_core::{model::Pagination, SuppressionDirectory, SuppressionFilter};
use iris_db::PgSuppressionRepository;
use iris_testkit::{base_database_url, TestDb};
use sqlx::PgPool;
use uuid::Uuid;

async fn setup() -> Option<(TestDb, PgSuppressionRepository)> {
    if PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    let db = TestDb::new().await;
    let repo = PgSuppressionRepository::new(db.pool().clone(), None);
    Some((db, repo))
}

async fn exec(db: &TestDb, sql: &str) {
    sqlx::raw_sql(sql).execute(db.pool()).await.unwrap();
}

fn filter(search: &str, source: &str, active: Option<bool>) -> SuppressionFilter {
    SuppressionFilter {
        search: search.into(),
        source: source.into(),
        reason: String::new(),
        active,
    }
}

fn row(address: &str, days: Option<i64>) -> ImportRow {
    ImportRow {
        address: address.into(),
        mailclass: String::new(),
        reason: "imported".into(),
        expires_at: days.map(|d| Utc::now() + Duration::days(d)),
    }
}

fn counts(added: u64, updated: u64, unchanged: u64) -> ImportCounts {
    ImportCounts {
        added,
        unchanged,
        updated,
    }
}

const ENTRIES: &str = "INSERT INTO suppression_entries
    (address, mailclass, reason, source, expires_at, created_at) VALUES
    ('Anna_B@x.test', '', 'r', 'manual', NULL, now() - interval '3 hours'),
    ('annaxb@x.test', '', 'r', 'log', now() + interval '1 day', now() - interval '2 hours'),
    ('old@y.test', '', 'r', 'log', now() - interval '1 day', now() - interval '1 hour')";

#[tokio::test]
async fn entries_are_found_by_part_source_and_state() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    exec(&db, ENTRIES).await;
    let cases = [
        (
            filter("", "", None),
            vec!["old@y.test", "annaxb@x.test", "Anna_B@x.test"],
        ),
        (
            filter(" ANNA", "", None),
            vec!["annaxb@x.test", "Anna_B@x.test"],
        ),
        // No placeholders: `_` and `%` mean themselves.
        (filter("a_b", "", None), vec!["Anna_B@x.test"]),
        (filter("%", "", None), vec![]),
        (filter("", "log", None), vec!["old@y.test", "annaxb@x.test"]),
        (filter("", "", Some(false)), vec!["old@y.test"]),
        (filter("x.test", "log", Some(true)), vec!["annaxb@x.test"]),
    ];
    for (f, wanted) in cases {
        let page = repo.search(&f, Pagination::default()).await.unwrap();
        let found: Vec<_> = page.items.iter().map(|e| e.address.as_str()).collect();
        assert_eq!(found, wanted, "{f:?}");
        assert_eq!(page.total, wanted.len() as u64, "{f:?}");
    }
    let by_reason = SuppressionFilter {
        reason: "MANU".into(),
        ..SuppressionFilter::default()
    };
    exec(
        &db,
        "UPDATE suppression_entries SET reason = 'by manual work' WHERE source = 'manual'",
    )
    .await;
    let page = repo
        .search(&by_reason, Pagination::default())
        .await
        .unwrap();
    assert_eq!((page.total, page.items[0].source.as_str()), (1, "manual"));
    let second = Pagination {
        page: 2,
        page_size: 1,
    };
    let page = repo
        .search(&filter("anna", "", None), second)
        .await
        .unwrap();
    assert_eq!((page.items.len(), page.total), (1, 2));
    assert_eq!(page.items[0].address, "Anna_B@x.test");
}

#[tokio::test]
async fn a_lookup_tells_the_cause_and_what_happened_lately() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    exec(
        &db,
        "INSERT INTO suppression_entries (address, mailclass, reason, source, expires_at, created_at) VALUES
            ('Bob@x.test', 'bulk', 'r', 'log', now() - interval '1 day', now() - interval '3 days'),
            ('bob@x.test', '', 'hard-bounce', 'log', NULL, now() - interval '1 day');
         INSERT INTO mail_records (occurred_at, kumo_id, type, recipient, response) VALUES
            (now() - interval '26 hours', 'a', 'Bounce', 'BOB@x.test', '550 older'),
            (now() - interval '24 hours', 'b', 'Bounce', 'bob@x.test', '550 no such user'),
            (now() - interval '1 hour', 'c', 'Delivery', 'bob@x.test', '250 ok'),
            (now() - interval '1 hour', 'd', 'Bounce', 'other@x.test', '550 other');
         INSERT INTO soft_bounce_counters (address, count) VALUES ('bob@x.test', 2);",
    )
    .await;
    let found = repo.lookup("BOB@X.test", true).await.unwrap();
    let entries: Vec<_> = found.entries.iter().map(|e| e.address.as_str()).collect();
    assert_eq!(entries, ["bob@x.test", "Bob@x.test"], "in force first");
    let cause = found.cause.unwrap();
    assert_eq!(
        (cause.kind.as_str(), cause.response.as_str()),
        ("Bounce", "550 no such user")
    );
    assert_eq!(found.soft_bounces.unwrap().count, 2);
    let recent: Vec<_> = found.recent.iter().map(|r| r.kind.as_str()).collect();
    assert_eq!(recent, ["Delivery", "Bounce", "Bounce"]);

    let found = repo.lookup("bob@x.test", false).await.unwrap();
    assert!(found.cause.is_none() && found.recent.is_empty());
    let found = repo.lookup("nobody@x.test", true).await.unwrap();
    assert!(found.entries.is_empty() && found.cause.is_none() && found.soft_bounces.is_none());
}

#[tokio::test]
async fn the_cause_can_be_a_bounce_message_or_a_complaint() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    exec(
        &db,
        "INSERT INTO suppression_entries (address, reason, source) VALUES
            ('d@x.test', 'r', 'dsn'), ('f@x.test', 'r', 'fbl'), ('m@x.test', 'r', 'manual');
         INSERT INTO dsn_messages (recipient, classification, diagnostic, raw) VALUES
            ('D@x.test', '', E'Subject: x\nStatus: 5.1.1\nDiagnostic-Code: smtp; 550 gone\n\nbody', '');
         INSERT INTO feedback_reports (original_rcpt, feedback_type) VALUES ('F@x.test', 'abuse');",
    )
    .await;
    for (address, wanted) in [
        ("d@x.test", Some(("Bounce message", "5.1.1 smtp; 550 gone"))),
        ("f@x.test", Some(("Complaint", "abuse"))),
        ("m@x.test", None),
    ] {
        let cause = repo.lookup(address, true).await.unwrap().cause;
        let found = cause
            .as_ref()
            .map(|c| (c.kind.as_str(), c.response.as_str()));
        assert_eq!(found, wanted, "{address}");
    }
}

#[tokio::test]
async fn an_import_adds_and_only_ever_blocks_for_longer() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    exec(
        &db,
        "INSERT INTO suppression_entries (address, reason, source, expires_at) VALUES
            ('manual@x.test', 'mine', 'manual', now() + interval '1 day'),
            ('Longer@x.test', 'r', 'log', now() + interval '10 days'),
            ('shorter@x.test', 'r', 'log', now() + interval '90 days'),
            ('ever@x.test', 'r', 'log', NULL),
            ('gone@x.test', 'mine', 'manual', now() - interval '1 day')",
    )
    .await;
    let rows = || {
        vec![
            row("new@x.test", None),
            row("Manual@x.test", None),
            row("longer@x.test", Some(30)),
            row("shorter@x.test", Some(30)),
            row("ever@x.test", Some(30)),
            row("gone@x.test", Some(30)),
        ]
    };
    assert_eq!(repo.import(rows(), false).await.unwrap(), counts(1, 2, 3));
    let state: Vec<(String, String, Option<i32>)> = sqlx::query_as(
        "SELECT address, source, round(extract(epoch FROM expires_at - now()) / 86400)::int
         FROM suppression_entries ORDER BY lower(address)",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    let state: Vec<_> = state
        .iter()
        .map(|(a, s, d)| (a.as_str(), s.as_str(), *d))
        .collect();
    assert_eq!(
        state,
        [
            ("ever@x.test", "log", None),
            ("gone@x.test", "import", Some(30)),
            ("Longer@x.test", "import", Some(30)),
            ("manual@x.test", "manual", Some(1)),
            ("new@x.test", "import", None),
            ("shorter@x.test", "log", Some(90)),
        ]
    );
    // Only what changed goes to KumoMTA's lookup.
    let marked: Vec<String> =
        sqlx::query_scalar("SELECT address FROM suppression_cache_sync ORDER BY lower(address)")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(marked, ["gone@x.test", "Longer@x.test", "new@x.test"]);

    // With replace, the list decides; doing it again changes nothing.
    let again = rows();
    assert_eq!(repo.import(again.clone(), true).await.unwrap().added, 0);
    assert_eq!(repo.import(again, true).await.unwrap(), counts(0, 0, 6));
    let found = repo.lookup("manual@x.test", false).await.unwrap().entries;
    assert_eq!(
        (found[0].source.as_str(), found[0].expires_at),
        ("import", None)
    );
}

#[tokio::test]
async fn an_export_gives_every_entry_once() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let rows = (0..25)
        .map(|n| row(&format!("a{n}@x.test"), None))
        .collect();
    repo.import(rows, false).await.unwrap();
    exec(&db, ENTRIES).await;
    let (mut after, mut found) = (None::<Uuid>, vec![]);
    loop {
        let part = repo
            .export(&filter("", "import", None), after, 10)
            .await
            .unwrap();
        after = part.last().map(|e| e.id);
        let last = part.len() < 10;
        found.extend(part.into_iter().map(|e| e.address));
        if last {
            break;
        }
    }
    found.sort();
    found.dedup();
    assert_eq!(found.len(), 25);
}
