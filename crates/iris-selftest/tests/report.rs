//! Report invariant + verdict rollup (T005a, T006a).

use iris_selftest::report::{
    verdict_of, AggregateVerdict, CheckCategory, CheckResult, CheckStatus,
};

fn r(status: CheckStatus) -> CheckResult {
    match status {
        CheckStatus::Pass => CheckResult::pass(CheckCategory::Dns, "x", "c", None),
        s => CheckResult::non_pass(CheckCategory::Dns, "x", "c", s, None, "hint"),
    }
}

#[test]
fn non_pass_always_has_a_hint() {
    for s in [CheckStatus::Warn, CheckStatus::Fail, CheckStatus::Unknown] {
        assert!(r(s).hint.is_some(), "{s:?} must carry a hint");
    }
    assert!(r(CheckStatus::Pass).hint.is_none());
}

#[test]
fn verdict_rollup() {
    assert_eq!(verdict_of([].iter()), AggregateVerdict::Healthy);
    assert_eq!(
        verdict_of([r(CheckStatus::Pass)].iter()),
        AggregateVerdict::Healthy
    );
    assert_eq!(
        verdict_of([r(CheckStatus::Pass), r(CheckStatus::Warn)].iter()),
        AggregateVerdict::Warnings
    );
    assert_eq!(
        verdict_of([r(CheckStatus::Unknown)].iter()),
        AggregateVerdict::Warnings
    );
    assert_eq!(
        verdict_of([r(CheckStatus::Warn), r(CheckStatus::Fail)].iter()),
        AggregateVerdict::Failures
    );
}
