//! Live kumod adapter: policy is written to disk, and the reload-vs-restart
//! decision runs the matching shell hook (recorded via a marker file). No live
//! kumod is needed — the hooks are stand-ins the harness replaces with real
//! reload/restart triggers.

use std::path::PathBuf;

use iris_core::RenderedPolicy;
use iris_mta::{Hook, LiveKumoMta, MtaAdapter};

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
