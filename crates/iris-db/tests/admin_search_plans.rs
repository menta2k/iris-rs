//! Spec 020 — exercise the actual count and page queries, including ties.
use iris_core::{model::Search, repo::*, MonitoringRepository, Pagination};
use iris_db::{
    PgAuditRepository, PgDmarcRepository, PgDsnRepository, PgFeedbackRepository, PgMailRepository,
    PgMonitoringRepository, PgRspamdRepository, PgUserRepository, PgWorkerErrorRepository,
};
use iris_testkit::{base_database_url, TestDb};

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
async fn plans() {
    if !iris_testkit::postgres_available().await {
        return;
    }
    let db = TestDb::new().await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&base_database_url())
        .await
        .unwrap();
    sqlx::raw_sql(&format!("SET search_path TO {}, public;", db.schema()))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(&FIXTURES.replace("125", "12500"))
        .execute(&pool)
        .await
        .unwrap();
    for table in [
        "users",
        "user_roles",
        "roles",
        "mail_records",
        "audit_entries",
        "worker_error_logs",
        "dsn_messages",
        "feedback_reports",
        "dmarc_reports",
        "monitoring_probes",
        "monitoring_probe_events",
        "rspamd_filter_results",
    ] {
        sqlx::query(&format!("ANALYZE {table}"))
            .execute(&pool)
            .await
            .unwrap();
    }
    let q = search(1, "Needle%_");
    PgUserRepository::new(pool.clone())
        .search(q.clone())
        .await
        .unwrap();
    PgAuditRepository::new(pool.clone())
        .search(q.clone())
        .await
        .unwrap();
    PgMailRepository::new(pool.clone())
        .search(
            MailRecordFilter {
                kind: Some("Bounce".into()),
                ..Default::default()
            },
            q.clone(),
        )
        .await
        .unwrap();
    PgWorkerErrorRepository::new(pool.clone())
        .search(q.clone())
        .await
        .unwrap();
    PgDsnRepository::new(pool.clone())
        .search_dsn(q.clone())
        .await
        .unwrap();
    PgFeedbackRepository::new(pool.clone())
        .search_reports(q.clone())
        .await
        .unwrap();
    PgDmarcRepository::new(pool.clone())
        .search_reports(q.clone())
        .await
        .unwrap();
    PgRspamdRepository::new(pool.clone())
        .search(q.clone())
        .await
        .unwrap();
    PgMonitoringRepository::new(pool.clone())
        .search_probes(None, q)
        .await
        .unwrap();
    let plans:Vec<(String,String)> = sqlx::query_as("SELECT name, statement FROM pg_prepared_statements WHERE statement LIKE 'SELECT %FROM (%CROSS JOIN (SELECT lower(%' AND statement NOT LIKE '%pg_prepared_statements%'").fetch_all(&pool).await.unwrap();
    for (name, stmt) in &plans {
        let counts = stmt.starts_with("SELECT count") || stmt.starts_with("SELECT (SELECT count");
        // The mail log reads two tables, so it has each value twice.
        let values = match (stmt.contains("mail_records"), counts) {
            (true, true) => "'Needle%_','Bounce','Needle%_','Bounce'",
            (true, false) => "'Needle%_','Bounce',50,'Needle%_','Bounce',50,50,0",
            (false, true) => "'Needle%_'",
            (false, false) => "'Needle%_',50,0",
        };
        let plan: Vec<String> = sqlx::query_scalar(&format!(
            "EXPLAIN (ANALYZE, BUFFERS) EXECUTE {name}({values})"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        println!(
            "{} {}",
            if counts { "COUNT" } else { "PAGE" },
            plan.iter()
                .filter(|l| l.contains("Scan")
                    || l.contains("Execution Time")
                    || l.contains("Sort Method"))
                .map(|l| l.trim())
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }
    assert_eq!(plans.len(), 18);
}
