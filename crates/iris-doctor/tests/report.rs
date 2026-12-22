//! Unit tests for the doctor report model: verdict aggregation, exit codes, and
//! both renderers. No live infrastructure — the model is pure.

use iris_doctor::{Check, Health, Report};

fn report(checks: Vec<Check>) -> Report {
    Report::new("iris-1", "2026-12-22T00:00:00Z", checks)
}

#[test]
fn overall_is_the_worst_health_and_empty_is_ok() {
    assert_eq!(report(vec![]).overall(), Health::Ok);
    assert_eq!(
        report(vec![Check::ok("a", "fine"), Check::ok("b", "fine")]).overall(),
        Health::Ok
    );
    assert_eq!(
        report(vec![Check::ok("a", "fine"), Check::warn("b", "degraded")]).overall(),
        Health::Warn
    );
    assert_eq!(
        report(vec![
            Check::warn("a", "degraded"),
            Check::fail("b", "down"),
            Check::ok("c", "fine"),
        ])
        .overall(),
        Health::Fail
    );
}

#[test]
fn exit_code_is_nonzero_only_on_failure() {
    assert_eq!(report(vec![Check::ok("a", "fine")]).exit_code(), 0);
    // A warning alone is advisory, not a failure.
    assert_eq!(report(vec![Check::warn("a", "degraded")]).exit_code(), 0);
    assert_eq!(report(vec![Check::fail("a", "down")]).exit_code(), 1);
}

#[test]
fn health_is_ordered_ok_lt_warn_lt_fail() {
    assert!(Health::Ok < Health::Warn);
    assert!(Health::Warn < Health::Fail);
}

#[test]
fn text_render_lists_components_statuses_and_details() {
    let r = report(vec![
        Check::ok("postgres", "reachable, 12 hypertables").detail("version", "16.2"),
        Check::fail("valkey", "cluster_state:fail"),
    ]);
    let text = r.render_text(false);
    assert!(text.contains("iris-1"), "names the node: {text}");
    assert!(
        text.contains("overall: FAIL"),
        "overall reflects worst: {text}"
    );
    assert!(text.contains("postgres"), "lists postgres: {text}");
    assert!(text.contains("valkey"), "lists valkey: {text}");
    assert!(text.contains("OK"));
    assert!(text.contains("FAIL"));
    assert!(text.contains("version: 16.2"), "shows details: {text}");
    // Without color there are no ANSI escapes.
    assert!(!text.contains('\u{1b}'), "no ANSI when color=false");
}

#[test]
fn text_render_colorizes_when_asked() {
    let r = report(vec![Check::ok("postgres", "ok")]);
    assert!(
        r.render_text(true).contains('\u{1b}'),
        "ANSI when color=true"
    );
}

#[test]
fn json_render_has_overall_exit_code_and_checks() {
    let r = report(vec![
        Check::ok("postgres", "reachable").detail("version", "16.2"),
        Check::warn("valkey", "backlog high").detail("pending", "1200"),
    ]);
    let j = r.to_json();
    assert_eq!(j["node"], "iris-1");
    assert_eq!(j["overall"], "warn");
    assert_eq!(j["exit_code"], 0);
    let checks = j["checks"].as_array().expect("checks array");
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0]["component"], "postgres");
    assert_eq!(checks[0]["health"], "ok");
    assert_eq!(checks[0]["details"]["version"], "16.2");
    assert_eq!(checks[1]["health"], "warn");
    assert_eq!(checks[1]["details"]["pending"], "1200");
}

#[test]
fn json_overall_is_fail_and_exit_one_on_failure() {
    let j = report(vec![Check::fail("pg", "down")]).to_json();
    assert_eq!(j["overall"], "fail");
    assert_eq!(j["exit_code"], 1);
}
