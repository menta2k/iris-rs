//! T022 — stub MTA records applies and models the reload-vs-restart + missing
//! restart-hook fallback (spec FR-021).

use iris_core::RenderedPolicy;
use iris_mta::{MtaAdapter, StubMta};

fn policy() -> RenderedPolicy {
    RenderedPolicy {
        content: "kumo.on('init', function() end)".into(),
        checksum: "abc".into(),
        init_checksum: "init1".into(),
        lint_issues: vec![],
    }
}

#[tokio::test]
async fn reload_records_policy() {
    let mta = StubMta::new("/tmp/iris.lua", true);
    let out = mta.apply_config(&policy(), false).await.unwrap();
    assert!(!out.restarted);
    assert!(!out.manual_restart_required);
    assert_eq!(out.applied_path, "/tmp/iris.lua");
    assert_eq!(mta.last_applied().unwrap().checksum, "abc");
}

#[tokio::test]
async fn restart_with_hook() {
    let mta = StubMta::new("/tmp/iris.lua", true);
    let out = mta.apply_config(&policy(), true).await.unwrap();
    assert!(out.restarted);
    assert!(!out.manual_restart_required);
}

#[tokio::test]
async fn restart_without_hook_falls_back_and_flags() {
    let mta = StubMta::new("/tmp/iris.lua", false);
    let out = mta.apply_config(&policy(), true).await.unwrap();
    assert!(!out.restarted, "no hook → cannot actually restart");
    assert!(
        out.manual_restart_required,
        "must flag a manual restart is needed"
    );
}
