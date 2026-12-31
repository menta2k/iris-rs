//! Spec 041: the four parts of a message come from what was recorded with it.

use chrono::{DateTime, Duration, TimeZone, Utc};
use iris_core::investigation::{investigate, FactRow, Known};
use iris_core::message_facts::MessageFacts;

fn at(minutes: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2027, 1, 2, 10, 0, 0).unwrap() + Duration::minutes(minutes)
}

fn facts() -> MessageFacts {
    MessageFacts {
        submitted_via: Some("10.0.0.5:587".into()),
        submitted_by: Some("app-mailer".into()),
        client_address: Some("10.0.0.20".into()),
        submitted_at: Some(at(0)),
        vmta_group: Some("bulk".into()),
        source_address: Some("203.0.113.7".into()),
        dkim_identity: Some("example.com/s1".into()),
        response_code: Some(421),
        return_address: None,
    }
}

fn row(kind: &str, minutes: i64, attempt: i32) -> FactRow {
    FactRow {
        at: at(minutes),
        record_type: kind.into(),
        attempt: Some(attempt),
        sender: Some("news@example.com".into()),
        recipient: Some("user@example.net".into()),
        response: Some("421 try later".into()),
        peer: Some("mx.example.net".into()),
        node: Some("node-a".into()),
        egress_source: Some("vmta-3".into()),
        routing_rule: Some("Newsletters".into()),
        provider: Some("other".into()),
        facts: facts(),
        config_version: Some(12),
        ..Default::default()
    }
}

fn known() -> Known {
    Known {
        rules: ["Newsletters".to_string()].into(),
        groups: ["bulk".to_string()].into(),
        vmtas: ["vmta-3".to_string()].into(),
        dkim: ["example.com/s1".to_string()].into(),
        current_version: Some(12),
        kept_versions: [12].into(),
        records_facts: true,
    }
}

fn delivered() -> Vec<FactRow> {
    let mut last = row("Delivery", 20, 2);
    last.response = Some("250 OK".into());
    last.facts.response_code = Some(250);
    vec![
        row("TransientFailure", 1, 0),
        row("TransientFailure", 10, 1),
        last,
    ]
}

#[test]
fn deferred_twice_then_delivered() {
    let found = investigate("id-1", &delivered(), &known()).unwrap();
    assert_eq!(found.message.state, "delivered");
    assert!(found.message.finished);
    let results: Vec<_> = found
        .delivery
        .attempts
        .iter()
        .map(|a| (a.number, a.result, a.code))
        .collect();
    assert_eq!(
        results,
        [
            (1, "deferred", Some(421)),
            (2, "deferred", Some(421)),
            (3, "delivered", Some(250))
        ]
    );
    assert!(found.delivery.complete);
    assert_eq!(found.delivery.attempt_count, 3);
    assert_eq!(found.delivery.result.unwrap().record_type, "Delivery");
}

#[test]
fn submission_routing_and_signature_as_recorded() {
    let found = investigate("id-1", &delivered(), &known()).unwrap();
    let s = &found.submission;
    assert!(s.recorded && found.recording.facts);
    assert_eq!(s.via.as_deref(), Some("10.0.0.5:587"));
    assert_eq!(s.by.as_deref(), Some("app-mailer"));
    assert_eq!(s.client_address.as_deref(), Some("10.0.0.20"));
    assert_eq!(s.at, Some(at(0)));
    let r = &found.routing;
    assert_eq!(r.rule.as_ref().unwrap().name, "Newsletters");
    assert!(!r.no_rule);
    assert_eq!(r.group.as_ref().unwrap().name, "bulk");
    assert_eq!(r.vmta.as_ref().unwrap().name, "vmta-3");
    assert_eq!(r.source_address.as_deref(), Some("203.0.113.7"));
    assert_eq!(r.node.as_deref(), Some("node-a"));
    let version = r.config_version.as_ref().unwrap();
    assert!(version.number == 12 && version.kept && version.current);
    let dkim = found.authentication.dkim.unwrap();
    assert!(dkim.signed && dkim.exists);
    assert_eq!(dkim.domain.as_deref(), Some("example.com"));
    assert_eq!(dkim.selector.as_deref(), Some("s1"));
    assert_eq!(
        found.authentication.return_address.as_deref(),
        Some("news@example.com")
    );
}

#[test]
fn still_waiting() {
    let mut rows = delivered();
    rows.pop();
    rows[1].next_attempt = Some(at(40));
    let found = investigate("id-1", &rows, &known()).unwrap();
    assert_eq!(found.message.state, "waiting");
    assert!(!found.message.finished);
    assert_eq!(found.delivery.next_attempt, Some(at(40)));
    assert!(found.delivery.result.is_none());
}

#[test]
fn a_bounce_is_a_failure() {
    let mut rows = delivered();
    rows[2].record_type = "Bounce".into();
    let found = investigate("id-1", &rows, &known()).unwrap();
    assert_eq!(found.message.state, "failed");
    assert_eq!(found.delivery.attempts[2].result, "failed");
}

#[test]
fn the_past_is_not_replaced_by_the_present() {
    let now = Known {
        rules: ["Newsletters 2".to_string()].into(),
        groups: ["marketing".to_string()].into(),
        vmtas: ["vmta-9".to_string()].into(),
        dkim: ["example.com/s2".to_string()].into(),
        current_version: Some(15),
        kept_versions: [14, 15].into(),
        records_facts: true,
    };
    let found = investigate("id-1", &delivered(), &now).unwrap();
    let r = &found.routing;
    let rule = r.rule.as_ref().unwrap();
    assert!(rule.name == "Newsletters" && !rule.exists);
    let group = r.group.as_ref().unwrap();
    assert!(group.name == "bulk" && !group.exists);
    let vmta = r.vmta.as_ref().unwrap();
    assert!(vmta.name == "vmta-3" && !vmta.exists);
    let version = r.config_version.as_ref().unwrap();
    assert!(version.number == 12 && !version.kept && !version.current);
    let dkim = found.authentication.dkim.unwrap();
    assert!(dkim.signed && !dkim.exists);
    assert_eq!(dkim.selector.as_deref(), Some("s1"));
}

#[test]
fn a_message_of_before_shows_nothing_that_was_not_recorded() {
    let rows: Vec<FactRow> = delivered()
        .into_iter()
        .map(|r| FactRow {
            facts: MessageFacts::default(),
            config_version: None,
            routing_rule: None,
            ..r
        })
        .collect();
    let found = investigate("id-1", &rows, &known()).unwrap();
    assert!(!found.recording.facts && !found.submission.recorded);
    assert!(found.recording.facts_now);
    assert_eq!(found.submission.via, None);
    assert_eq!(found.submission.by, None);
    let r = &found.routing;
    assert!(r.rule.is_none() && !r.no_rule && r.group.is_none() && r.config_version.is_none());
    assert!(!r.no_group);
    assert_eq!(r.source_address, None);
    assert!(found.authentication.dkim.is_none());
    // What Mail Logs always had is still there.
    assert_eq!(r.vmta.as_ref().unwrap().name, "vmta-3");
    assert_eq!(found.delivery.attempts.len(), 3);
}

#[test]
fn no_rule_and_no_signature_are_said() {
    let rows: Vec<FactRow> = delivered()
        .into_iter()
        .map(|mut r| {
            r.routing_rule = Some(String::new());
            r.facts.dkim_identity = Some(String::new());
            r.facts.vmta_group = Some(String::new());
            r
        })
        .collect();
    let found = investigate("id-1", &rows, &known()).unwrap();
    assert!(found.routing.no_rule && found.routing.rule.is_none());
    assert!(found.routing.no_group && found.routing.group.is_none());
    let dkim = found.authentication.dkim.unwrap();
    assert!(!dkim.signed && dkim.domain.is_none());
}

#[test]
fn a_default_route_to_a_single_vmta_is_known_too() {
    let rows: Vec<FactRow> = delivered()
        .into_iter()
        .map(|mut r| {
            r.facts.vmta_group = Some("vmta-3".into());
            r
        })
        .collect();
    let group = investigate("id-1", &rows, &known()).unwrap().routing.group;
    assert!(group.unwrap().exists);
}

#[test]
fn missing_attempts_are_admitted() {
    let rows = vec![delivered().pop().unwrap()];
    let found = investigate("id-1", &rows, &known()).unwrap();
    assert_eq!(found.delivery.attempt_count, 3);
    assert_eq!(found.delivery.attempts.len(), 1);
    assert!(!found.delivery.complete);
}

#[test]
fn refusals_that_kumomta_counts_the_same_are_still_two_attempts() {
    let rows = vec![row("TransientFailure", 1, 0), row("TransientFailure", 2, 0)];
    let found = investigate("id-1", &rows, &known()).unwrap();
    let numbers: Vec<_> = found.delivery.attempts.iter().map(|a| a.number).collect();
    assert_eq!(numbers, [1, 2]);
    assert!(found.delivery.complete);
    assert_eq!(found.delivery.attempt_count, 2);
}

#[test]
fn the_signed_return_address_is_shown_when_it_was_noted() {
    let mut rows = delivered();
    rows[0].facts.return_address = Some("b+abc@bounce.example.com".into());
    let found = investigate("id-1", &rows, &known()).unwrap();
    assert_eq!(
        found.authentication.return_address.as_deref(),
        Some("b+abc@bounce.example.com")
    );
}

#[test]
fn receptions_and_moves_are_steps() {
    let mut rows = delivered();
    rows.insert(0, row("Reception", 0, 0));
    rows.insert(2, row("AdminRebind", 5, 1));
    let found = investigate("id-1", &rows, &known()).unwrap();
    let kinds: Vec<_> = found
        .delivery
        .steps
        .iter()
        .map(|s| s.record_type.as_str())
        .collect();
    assert_eq!(kinds, ["Reception", "AdminRebind"]);
    assert_eq!(found.delivery.attempts.len(), 3);
}

#[test]
fn the_time_of_an_older_message_comes_from_its_id() {
    let id = "d7ef987b8f6e11efb2cc0242ac120002";
    let rows: Vec<FactRow> = delivered()
        .into_iter()
        .map(|r| FactRow {
            facts: MessageFacts::default(),
            ..r
        })
        .collect();
    let found = investigate(id, &rows, &known()).unwrap();
    assert_eq!(found.submission.at, iris_core::message_created_at(id));
    assert!(found.submission.at.is_some());
}

#[test]
fn nothing_recorded_is_nothing_found() {
    assert!(investigate("id-1", &[], &known()).is_none());
}
