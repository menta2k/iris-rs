//! Spec 004 US5 (T036): verdict → header mapping and the result-row shape
//! `{msgid, action, score, sorted symbols, reason}`, with symbols sorted
//! deterministically.

use iris_rspamd::{RspamdAction, RspamdVerdict};

fn verdict(score: f64, action: RspamdAction, symbols: &[&str]) -> RspamdVerdict {
    RspamdVerdict {
        score,
        action,
        symbols: symbols.iter().map(|s| (*s).to_string()).collect(),
    }
}

#[test]
fn spam_verdict_adds_all_headers() {
    let v = verdict(9.5, RspamdAction::Reject, &["BAYES_SPAM"]);
    let h = v.enrichment_headers();
    assert!(h.contains(&("X-Spam-Score".into(), "9.50".into())), "{h:?}");
    assert!(
        h.contains(&("X-Rspamd-Action".into(), "reject".into())),
        "{h:?}"
    );
    assert!(h.contains(&("X-Spam".into(), "Yes".into())), "{h:?}");
    assert!(
        h.contains(&("X-Spam-Status".into(), "Yes, score=9.50".into())),
        "{h:?}"
    );
}

#[test]
fn ham_verdict_omits_spam_flags() {
    let v = verdict(-1.0, RspamdAction::NoAction, &[]);
    let h = v.enrichment_headers();
    // Score + action always present...
    assert!(h.iter().any(|(k, _)| k == "X-Spam-Score"));
    assert!(h.contains(&("X-Rspamd-Action".into(), "no action".into())));
    // ...but no spam flag for ham.
    assert!(!h.iter().any(|(k, _)| k == "X-Spam"), "{h:?}");
    assert!(!h.iter().any(|(k, _)| k == "X-Spam-Status"), "{h:?}");
}

#[test]
fn greylist_is_not_spam() {
    assert!(!RspamdAction::Greylist.is_spam());
    assert!(!RspamdAction::NoAction.is_spam());
    assert!(RspamdAction::AddHeader.is_spam());
    assert!(RspamdAction::Rewrite.is_spam());
    assert!(RspamdAction::SoftReject.is_spam());
    assert!(RspamdAction::Reject.is_spam());
}

#[test]
fn result_row_has_sorted_symbols_and_shape() {
    let v = verdict(5.25, RspamdAction::AddHeader, &["ZZZ", "AAA", "MMM"]);
    let row = v.result_row("msg-123", "score above add-header threshold");
    assert_eq!(row["msgid"], "msg-123");
    assert_eq!(row["action"], "add header");
    assert_eq!(row["score"], 5.25);
    assert_eq!(row["reason"], "score above add-header threshold");
    assert_eq!(
        row["symbols"],
        serde_json::json!(["AAA", "MMM", "ZZZ"]),
        "symbols must be sorted deterministically"
    );
}

#[test]
fn action_names_are_canonical() {
    assert_eq!(RspamdAction::NoAction.rspamd_name(), "no action");
    assert_eq!(RspamdAction::Rewrite.rspamd_name(), "rewrite subject");
    assert_eq!(RspamdAction::SoftReject.rspamd_name(), "soft reject");
}
