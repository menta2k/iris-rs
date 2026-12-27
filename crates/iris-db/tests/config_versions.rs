//! Spec 011: the configuration is read at one moment, and its history is complete.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iris_core::{
    AppliedVersion, ConfigCatalogRepository, ConfigHistoryRepository, ConfigStateRepository,
    ErrorKind, Pagination, Revision, VersionId,
};
use iris_db::{PgConfigCatalogRepository, PgConfigStateRepository};
use iris_testkit::{base_database_url, TestDb};
use serde_json::json;

async fn setup() -> Option<(TestDb, PgConfigStateRepository)> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return None;
    }
    let db = TestDb::new().await;
    let repo = PgConfigStateRepository::new(db.pool().clone());
    Some((db, repo))
}

fn applied(revision: &str) -> AppliedVersion {
    AppliedVersion {
        content: format!("-- {revision}"),
        checksum: format!("sum {revision}"),
        init_checksum: "init".into(),
        published: None,
        policy_format: 1,
        author: "op@example.com".into(),
        note: Some("why".into()),
        revision: Revision(revision.into()),
        stored_snapshot: json!({ "node_scoped": true }),
        stored_content: format!("-- masked {revision}"),
        summary: json!({ "vmta": { "added": 1 } }),
        rollout: None,
    }
}

/// Two tables are always changed together. A reader must never see one without the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_concurrent_edit_is_read_completely_or_not_at_all() {
    let Some((db, _)) = setup().await else { return };
    let pool = db.pool().clone();
    for sql in [
        "INSERT INTO listeners (name, kind, port, hostname) VALUES ('l', 'submission', 1, 'h')",
        "INSERT INTO tls_policies (domain, mode) VALUES ('1', 'require')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let writer = tokio::spawn({
        let (pool, stop) = (pool.clone(), stop.clone());
        async move {
            for n in 2.. {
                if stop.load(Ordering::Relaxed) {
                    return n;
                }
                let mut tx = pool.begin().await.unwrap();
                sqlx::query("UPDATE listeners SET port = $1")
                    .bind(n % 60_000)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                sqlx::query("UPDATE tls_policies SET domain = $1")
                    .bind((n % 60_000).to_string())
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                tx.commit().await.unwrap();
            }
            unreachable!()
        }
    });
    let repo = PgConfigCatalogRepository::new(pool);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..300 {
        let c = repo.read().await.unwrap();
        assert_eq!(c.listeners[0].port.to_string(), c.tls_policies[0].domain);
        seen.insert(c.listeners[0].port);
    }
    stop.store(true, Ordering::Relaxed);
    assert!(
        writer.await.unwrap() > 50 && seen.len() > 10,
        "edits ran meanwhile"
    );
}

#[tokio::test]
async fn a_version_is_added_for_every_change() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    assert!(repo.active_version().await.unwrap().is_none());
    let first = repo.save(&applied("a")).await.unwrap();
    assert!(first.created);
    let again = repo.save(&applied("a")).await.unwrap();
    assert_eq!((again.version, again.created), (first.version, false));
    let second = repo.save(&applied("b")).await.unwrap();
    // The first configuration again is a new version: it was not active any more.
    let third = repo.save(&applied("a")).await.unwrap();
    assert!(second.created && third.created && third.version > second.version);

    let page = repo
        .versions(Pagination {
            page: 1,
            page_size: 2,
        })
        .await
        .unwrap();
    assert_eq!((page.total, page.items.len()), (3, 2));
    assert_eq!(page.items[0].version, third.version, "newest first");
    let active: Vec<_> = page.items.iter().map(|v| v.active).collect();
    assert_eq!(active, [true, false]);

    let v = repo.version(second.version).await.unwrap();
    assert_eq!(
        (v.info.author.as_str(), v.info.note.as_deref()),
        ("op@example.com", Some("why"))
    );
    assert_eq!(v.info.summary, json!({ "vmta": { "added": 1 } }));
    assert_eq!((v.content.as_str(), v.policy_format), ("-- masked b", 1));
    assert_eq!(v.info.restored_from, None);
    let state = repo.get().await.unwrap();
    assert_eq!(
        (state.content.as_str(), state.checksum.as_str()),
        ("-- a", "sum a")
    );
    assert_eq!(
        repo.active_version().await.unwrap().unwrap().info.version,
        third.version
    );
    let missing = repo.version(VersionId(999)).await.unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn state_and_version_are_saved_together_or_not_at_all() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    repo.save(&applied("a")).await.unwrap();
    // The version is refused after the state was written.
    let bad = AppliedVersion {
        note: Some("x".repeat(501)),
        ..applied("b")
    };
    assert!(repo.save(&bad).await.is_err());
    assert_eq!(repo.get().await.unwrap().checksum, "sum a");
    assert_eq!(repo.versions(Pagination::default()).await.unwrap().total, 1);
}

#[tokio::test]
async fn a_deposed_leader_saves_nothing() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    let published = |revision: &str, epoch| AppliedVersion {
        published: Some((json!({ "epoch": epoch }).to_string(), epoch)),
        ..applied(revision)
    };
    repo.save(&published("new", 5)).await.unwrap();
    let error = repo.save(&published("old", 4)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Conflict);
    let state = repo.get().await.unwrap();
    assert_eq!((state.checksum.as_str(), state.epoch), ("sum new", 5));
    let v = repo.active_version().await.unwrap().unwrap();
    assert_eq!((v.revision.0.as_str(), v.epoch), ("new", 5));
}

#[tokio::test]
async fn the_latest_200_and_the_active_one_are_kept() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let mut last = VersionId(0);
    for i in 0..205 {
        last = repo.save(&applied(&format!("r{i}"))).await.unwrap().version;
    }
    let page = repo
        .versions(Pagination {
            page: 2,
            page_size: 100,
        })
        .await
        .unwrap();
    assert_eq!(page.total, 200);
    assert_eq!(page.items.last().unwrap().version, VersionId(last.0 - 199));
    let gone = repo.version(VersionId(last.0 - 200)).await.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);

    // Nobody can change a version, not even with SQL.
    let edit = sqlx::query("UPDATE config_versions SET author = 'x'")
        .execute(db.pool())
        .await;
    assert!(edit.unwrap_err().to_string().contains("cannot be changed"));
}

#[tokio::test]
async fn a_pending_restore_is_noted_on_the_matching_apply_only() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let pending = |revision: &'static str| {
        let pool = db.pool().clone();
        async move {
            sqlx::query("INSERT INTO config_restore_pending VALUES (1, 7, $1, 'op')")
                .bind(revision)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    for (revision, expected) in [("a", Some(VersionId(7))), ("other", None)] {
        pending(revision).await;
        let v = repo
            .save(&applied(if expected.is_some() { "a" } else { "b" }))
            .await
            .unwrap();
        let v = repo.version(v.version).await.unwrap();
        assert_eq!(v.info.restored_from, expected);
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM config_restore_pending")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(left, 0);
    }
}

/// Also between two repositories, as on two nodes, and without using up the pool.
#[tokio::test]
async fn only_one_apply_runs_at_a_time() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let other = PgConfigStateRepository::new(db.pool().clone());
    let held = repo.lock().await.unwrap();
    let waiting: Vec<_> = (0..20)
        .map(|_| {
            let repo = repo.clone();
            tokio::spawn(async move { drop(repo.lock().await.unwrap()) })
        })
        .collect();
    let elsewhere = tokio::spawn(async move { drop(other.lock().await.unwrap()) });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!elsewhere.is_finished() && waiting.iter().all(|w| !w.is_finished()));
    repo.get().await.unwrap(); // a connection is still free
    drop(held);
    let all = async {
        for w in waiting {
            w.await.unwrap();
        }
        elsewhere.await.unwrap();
    };
    tokio::time::timeout(Duration::from_secs(10), all)
        .await
        .unwrap();
}
