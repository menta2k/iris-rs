//! Live kumod adapter: policy is written to disk, and the reload-vs-restart
//! decision runs the matching shell hook (recorded via a marker file). No live
//! kumod is needed — the hooks are stand-ins the harness replaces with real
//! reload/restart triggers.

use std::path::PathBuf;

use iris_core::RenderedPolicy;
use iris_mta::{Hook, LiveKumoMta, MtaAdapter, MtaCommand};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Spawn a one-shot HTTP/1.1 server that answers the first request with
/// `body` (200 OK), then returns its `http://127.0.0.1:<port>` base URL. Stands
/// in for kumod's `/metrics` endpoint without a mock-HTTP dependency.
async fn serve_once(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await; // drain the request line + headers
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.flush().await;
        }
    });
    format!("http://{addr}")
}

fn http_json(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
}

/// Spawn a long-lived HTTP/1.1 server that routes kumod admin requests by
/// `METHOD PATH` (read from the request line) to a canned JSON response. Stands
/// in for kumod's admin API across several requests (suspend list + delete).
async fn serve_admin() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let line = req.lines().next().unwrap_or("");
            let body = match line {
                l if l.starts_with("POST /api/admin/suspend/v1") => r#"{"id":"sus-1"}"#,
                l if l.starts_with("GET /api/admin/suspend/v1") => {
                    r#"[{"id":"sus-1","tenant":"transactional","domain":"example.com"}]"#
                }
                l if l.starts_with("DELETE /api/admin/suspend/v1") => r#"{"ok":true}"#,
                l if l.starts_with("POST /api/admin/bounce/v1") => r#"{"id":"bnc-1"}"#,
                _ => r#"{}"#,
            };
            let _ = sock.write_all(http_json(body).as_bytes()).await;
            let _ = sock.flush().await;
        }
    });
    format!("http://{addr}")
}

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("iris-mta-live-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn policy(content: &str, init: &str) -> RenderedPolicy {
    RenderedPolicy {
        content: content.to_string(),
        checksum: "c".into(),
        init_checksum: init.to_string(),
        lint_issues: vec![],
    }
}

#[tokio::test]
async fn reload_writes_policy_and_runs_reload_hook() {
    let dir = unique_dir("reload");
    let cfg = dir.join("iris_generated.lua");
    let marker = dir.join("reloaded");
    let reload = Hook {
        url: String::new(),
        command: format!("touch {}", marker.display()),
    };
    let mta = LiveKumoMta::new(&cfg, reload, Hook::default());

    let out = mta
        .apply_config(&policy("-- v1\n", "init1"), false)
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "-- v1\n");
    assert!(marker.exists(), "reload hook must have run");
    assert!(!out.restarted);
    assert!(!out.manual_restart_required);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn restart_runs_restart_hook_not_reload() {
    let dir = unique_dir("restart");
    let cfg = dir.join("iris_generated.lua");
    let reloaded = dir.join("reloaded");
    let restarted = dir.join("restarted");
    let reload = Hook {
        url: String::new(),
        command: format!("touch {}", reloaded.display()),
    };
    let restart = Hook {
        url: String::new(),
        command: format!("touch {}", restarted.display()),
    };
    let mta = LiveKumoMta::new(&cfg, reload, restart);

    let out = mta
        .apply_config(&policy("-- v2\n", "init2"), true)
        .await
        .unwrap();

    assert!(out.restarted, "restart decision must run the restart hook");
    assert!(!out.manual_restart_required);
    assert!(restarted.exists(), "restart hook ran");
    assert!(!reloaded.exists(), "reload hook must NOT run on a restart");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn restart_without_hook_falls_back_to_reload_and_flags() {
    let dir = unique_dir("norestart");
    let cfg = dir.join("iris_generated.lua");
    // No restart hook configured, but a restart is required.
    let mta = LiveKumoMta::new(&cfg, Hook::default(), Hook::default());

    let out = mta
        .apply_config(&policy("-- v3\n", "init3"), true)
        .await
        .unwrap();

    assert!(!out.restarted);
    assert!(
        out.manual_restart_required,
        "a required-but-unhooked restart must flag manual_restart_required"
    );
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "-- v3\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn write_is_atomic_and_overwrites() {
    let dir = unique_dir("atomic");
    let cfg = dir.join("sub").join("iris_generated.lua"); // parent auto-created
    let mta = LiveKumoMta::new(&cfg, Hook::default(), Hook::default());

    mta.apply_config(&policy("-- first\n", "i"), false)
        .await
        .unwrap();
    mta.apply_config(&policy("-- second\n", "i"), false)
        .await
        .unwrap();

    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), "-- second\n");
    // No temp file left behind.
    assert!(!cfg.with_file_name("iris_generated.lua.iris-tmp").exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn list_queues_scrapes_metrics_into_per_route_queues() {
    let metrics = "\
# TYPE scheduled_count gauge
scheduled_count{queue=\"transactional@example.com\"} 2
scheduled_count{queue=\"iris-mass-mailing@example.com\"} 57
";
    let base = serve_once(metrics).await;
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);

    let queues = mta.list_queues().await.unwrap();

    assert_eq!(queues.len(), 2);
    // Largest backlog first — the bulk queue, kept distinct from transactional.
    assert_eq!(queues[0].name, "iris-mass-mailing@example.com");
    assert_eq!(queues[0].messages, 57);
    assert_eq!(queues[1].name, "transactional@example.com");
    assert_eq!(queues[1].messages, 2);
}

#[tokio::test]
async fn list_queues_errors_when_kumod_unreachable() {
    // Point at a port nothing is listening on; the scrape must fail loudly
    // rather than returning an empty list that reads as "no queued mail".
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default())
        .with_admin_url("http://127.0.0.1:1");

    let err = mta.list_queues().await.unwrap_err();
    assert!(
        err.to_string().to_lowercase().contains("metrics"),
        "error should name the failed metrics scrape, got: {err}"
    );
}

#[tokio::test]
async fn suspend_queue_posts_and_reports_id() {
    let base = serve_admin().await;
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);

    let out = mta
        .execute(MtaCommand::SuspendQueue(
            "transactional@example.com".to_string(),
        ))
        .await
        .unwrap();

    assert!(
        out.contains("sus-1"),
        "summary names the suspension id: {out}"
    );
}

#[tokio::test]
async fn resume_queue_cancels_matching_suspension() {
    let base = serve_admin().await;
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);

    let out = mta
        .execute(MtaCommand::ResumeQueue(
            "transactional@example.com".to_string(),
        ))
        .await
        .unwrap();

    assert!(
        out.contains("cancelled 1"),
        "the one matching suspension is cancelled: {out}"
    );
}

#[tokio::test]
async fn resume_reports_none_when_no_match() {
    let base = serve_admin().await;
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);

    // The mock lists a suspension for transactional@…, not this queue.
    let out = mta
        .execute(MtaCommand::ResumeQueue(
            "iris-mass-mailing@example.com".to_string(),
        ))
        .await
        .unwrap();

    assert!(out.contains("no active suspension"), "got: {out}");
}

#[tokio::test]
async fn bounce_queue_posts_and_reports_id() {
    let base = serve_admin().await;
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);

    let out = mta
        .execute(MtaCommand::BounceQueue(
            "iris-mass-mailing@example.com".to_string(),
        ))
        .await
        .unwrap();

    assert!(out.contains("bnc-1"), "summary names the bounce id: {out}");
}

#[tokio::test]
async fn suspend_refuses_broad_selector() {
    let base = serve_admin().await;
    let mta = LiveKumoMta::new("/unused", Hook::default(), Hook::default()).with_admin_url(base);

    // An empty queue name has no matcher — must be refused, not sent (which
    // would suspend all mail).
    let err = mta
        .execute(MtaCommand::SuspendQueue(String::new()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("all mail"), "got: {err}");
}

#[tokio::test]
async fn an_operator_gets_the_real_result_of_a_hook() {
    use iris_core::ErrorKind;
    let hook = |command: &str| Hook {
        url: String::new(),
        command: command.into(),
    };
    let mta = LiveKumoMta::new("/unused", hook("true"), hook("echo broken >&2; exit 3"));
    assert!(mta.execute(MtaCommand::ReloadService).await.is_ok());
    let failed = mta.execute(MtaCommand::RestartService).await.unwrap_err();
    assert_eq!(failed.kind(), ErrorKind::Dependency);
    assert!(failed.message.contains("broken"), "{failed}");

    let none = LiveKumoMta::new("/unused", Hook::default(), Hook::default());
    for command in [MtaCommand::ReloadService, MtaCommand::RestartService] {
        let missing = none.execute(command).await.unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::Conflict);
    }
}
