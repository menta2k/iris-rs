//! Spec 020 — exercise the actual count and page queries, including ties.
use iris_core::{model::Search, repo::*, MonitoringRepository, Pagination};
use iris_db::{
    PgAuditRepository, PgDmarcRepository, PgDsnRepository, PgFeedbackRepository, PgMailRepository,
    PgMonitoringRepository, PgRspamdRepository, PgUserRepository, PgWorkerErrorRepository,
};
use iris_testkit::TestDb;
use std::collections::HashSet;

fn search(page: u32, q: &str) -> Search {
    Search::new(
        Pagination {
            page,
            page_size: 50,
        },
        Some(q.to_owned()),
    )
}

const FIXTURES: &str = r#"
CREATE TEMP TABLE examples AS SELECT i, CASE WHEN i = 125 THEN 'Needle%_' ELSE 'NeedleX' END || i AS label FROM generate_series(1,125) i;
INSERT INTO users (email,password_hash) SELECT label||'@test.invalid','hidden' FROM examples;
INSERT INTO user_roles SELECT u.id,r.id FROM users u CROSS JOIN roles r WHERE u.email LIKE '%125@%' AND r.name IN ('owner','operator');
INSERT INTO audit_entries (action, success) SELECT label,true FROM examples;
INSERT INTO worker_error_logs (worker,error) SELECT 'reader',label FROM examples;
INSERT INTO mail_records (type,kumo_id,response) SELECT 'Bounce',label,label FROM examples;
INSERT INTO mail_records (type,kumo_id,response) VALUES ('Delivery','other','Needle%_');
INSERT INTO dsn_messages (diagnostic,raw) SELECT label,'hidden' FROM examples;
INSERT INTO feedback_reports (original_rcpt,verified) SELECT label,i = 125 FROM examples;
INSERT INTO dmarc_reports (report_id) SELECT label FROM examples;
INSERT INTO dmarc_records (report_id,count) SELECT id,i FROM dmarc_reports CROSS JOIN generate_series(1,3) i WHERE report_id = 'Needle%_125';
INSERT INTO rspamd_filter_results (message_id,score) SELECT label,0.5 FROM examples;
INSERT INTO monitoring_accounts (provider,host,username,password) VALUES ('a','localhost','one','hidden'), ('b','localhost','two','hidden');
INSERT INTO monitoring_probes (account_id,subject,token,placement)
    SELECT a.id,label,label,'missing' FROM examples JOIN monitoring_accounts a ON a.provider = CASE WHEN i = 125 THEN 'b' ELSE 'a' END;
INSERT INTO monitoring_probe_events (probe_id,event,occurred_at,detail)
    SELECT id,'failure',now()-interval '1 minute','{"error":"previous"}' FROM monitoring_probes WHERE token='Needle%_125';
INSERT INTO monitoring_probe_events (probe_id,event,detail)
    SELECT id,'failure','{"error":"latest"}' FROM monitoring_probes WHERE token='Needle%_125';
"#;

#[tokio::test]
async fn admin_search_counts_parent_rows_and_keeps_scope() {
    if !iris_testkit::postgres_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool();
    sqlx::raw_sql(FIXTURES).execute(pool).await.unwrap();
    // Check literal wildcards and stable paging for every list.
    macro_rules! pages {
        ($repo:ident.$method:ident $(,$arg:expr)*) => {{
            let mut ids = HashSet::new();
            for (page,length) in [(1,50),(2,50),(3,25),(4,0)] {
                let found = $repo.$method($($arg,)*search(page,"  ")).await.unwrap();
                assert_eq!(found.total,125);
                assert_eq!(found.items.len(),length);
                for item in found.items { assert!(ids.insert(item.id)); }
            }
            let found = $repo.$method($($arg,)*search(1," nEEdLe%_ ")).await.unwrap();
            assert_eq!(found.total,1);
            let one = found.items.into_iter().next().unwrap();
            assert!(ids.contains(&one.id));
            assert_eq!($repo.$method($($arg,)*search(1,"hidden")).await.unwrap().total,0);
            one
        }};
    }
    let users = PgUserRepository::new(pool.clone());
    pages!(users.search);
    let matched = users.search(search(1, "operator")).await.unwrap();
    assert_eq!(matched.total, 1);
    assert_eq!(matched.items[0].roles.len(), 2);
    let audit = PgAuditRepository::new(pool.clone());
    let event = pages!(audit.search);
    assert_eq!(
        audit
            .search(search(1, &event.occurred_at.to_rfc3339()))
            .await
            .unwrap()
            .total,
        125
    );
    let errors = PgWorkerErrorRepository::new(pool.clone());
    pages!(errors.search);
    let mail = PgMailRepository::new(pool.clone());
    pages!(
        mail.search,
        MailRecordFilter {
            kind: Some("Bounce".into()),
            ..Default::default()
        }
    );
    let dsn = PgDsnRepository::new(pool.clone());
    pages!(dsn.search_dsn);
    let feedback = PgFeedbackRepository::new(pool.clone());
    pages!(feedback.search_reports);
    assert_eq!(
        feedback
            .search_reports(search(1, "yes"))
            .await
            .unwrap()
            .total,
        1
    );
    let reports = PgDmarcRepository::new(pool.clone());
    let report = pages!(reports.search_reports);
    assert_eq!(report.records.len(), 3);
    let spam = PgRspamdRepository::new(pool.clone());
    pages!(spam.search);
    let probes = PgMonitoringRepository::new(pool.clone());
    let probe = pages!(probes.search_probes, None);
    for (q, total) in [
        ("latest", 1),
        ("previous", 0),
        ("did not arrive", 1),
        ("NeedleX", 0),
    ] {
        let found = probes
            .search_probes(Some(probe.account_id), search(1, q))
            .await
            .unwrap();
        assert_eq!(found.total, total);
        if total > 0 {
            assert_eq!(found.items[0].reason.as_deref(), Some("latest"));
        }
    }
}
