use super::*;

fn at(secs: i64) -> DateTime<Utc> {
    "2026-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + Duration::seconds(secs)
}

fn bad(subject: &str) -> Bad {
    Bad {
        subject: subject.into(),
        value: None,
        text: "t".into(),
        node: None,
    }
}

fn found(subjects: &[&str]) -> Findings {
    Findings {
        bad: subjects.iter().map(|s| bad(s)).collect(),
        ..Findings::default()
    }
}

fn settings(kind: AlertKind) -> AlertRuleSettings {
    AlertRuleSettings {
        name: " a ".into(),
        kind,
        params: Params::default(),
        severity: Severity::Warning,
        for_secs: 60,
        repeat_secs: None,
        channels: vec![],
        enabled: true,
    }
}

/// Runs the state machine over readings taken every 30 seconds; true is bad, `None`
/// not known. Returns when the incident was opened and closed.
fn run(for_secs: i32, readings: &[Option<bool>]) -> (Vec<i64>, Vec<i64>) {
    let (mut opened, mut closed) = (vec![], vec![]);
    let mut current: Vec<Course> = vec![];
    for (i, reading) in readings.iter().enumerate() {
        let secs = i64::try_from(i).unwrap() * 30;
        let findings = match reading {
            Some(true) => found(&["x"]),
            Some(false) => found(&[]),
            None => Findings::not_known(),
        };
        for step in next_steps(for_secs, &findings, &current, at(secs)) {
            match step {
                Next::Start { bad, open } => {
                    let state = if open {
                        opened.push(secs);
                        IncidentState::Open
                    } else {
                        IncidentState::Pending
                    };
                    current.push(Course {
                        subject: bad.subject,
                        state,
                        started_at: at(secs),
                        good_since: None,
                        bad_at: at(secs),
                    });
                }
                Next::Open(_) => {
                    opened.push(secs);
                    current[0].state = IncidentState::Open;
                    current[0].bad_at = at(secs);
                }
                Next::Update(_) => {
                    current[0].good_since = None;
                    current[0].bad_at = at(secs);
                }
                Next::Good(_) => current[0].good_since = Some(at(secs)),
                Next::Resolve(_) => {
                    closed.push(secs);
                    current.clear();
                }
                Next::Forget(_) => current.clear(),
            }
        }
    }
    (opened, closed)
}

#[test]
fn opens_after_the_duration_and_closes_after_the_recovery() {
    let (y, n, u) = (Some(true), Some(false), None);
    assert_eq!(
        run(60, &[y, y, y, y, n, n, n, n, n, n]),
        (vec![60], vec![240])
    );
    assert_eq!(run(0, &[y, n, n, n, n, n]), (vec![0], vec![150]));
    assert_eq!(run(60, &[y, y, n, y, y, n]), (vec![], vec![]), "too short");
    // Without data nothing starts, ends or is forgotten.
    assert_eq!(run(60, &[u, u, u, u]), (vec![], vec![]));
    assert_eq!(run(60, &[y, u, y]), (vec![60], vec![]));
    // After a long time without data it has not "lasted".
    assert_eq!(
        run(60, &[y, u, u, u, u, u, u, y, y, y]),
        (vec![270], vec![])
    );
    assert_eq!(run(0, &[y, u, u, u, u, u, u, u]), (vec![0], vec![]));
}

/// SC-002
#[test]
fn a_value_around_the_limit_causes_one_start_and_one_end() {
    for for_secs in [0, 30, 60] {
        for pattern in [[true, false, true, false], [true, true, true, false]] {
            let mut readings: Vec<_> = (0..20).map(|i| Some(pattern[i % 4])).collect();
            readings.extend([Some(false); 20]);
            let (opened, closed) = run(for_secs, &readings);
            assert!(opened.len() <= 1, "{for_secs} {pattern:?}: {opened:?}");
            assert_eq!(opened.len(), closed.len());
        }
    }
}

#[test]
fn unknown_subjects_stay_and_others_go_on() {
    let course = |subject: &str| Course {
        subject: subject.into(),
        state: IncidentState::Open,
        started_at: at(0),
        good_since: Some(at(0)),
        bad_at: at(0),
    };
    let findings = Findings {
        unknown: HashSet::from(["a".to_string()]),
        ..found(&["c", "c"])
    };
    let steps = next_steps(0, &findings, &[course("a"), course("b")], at(500));
    assert_eq!(
        steps,
        [
            Next::Start {
                bad: bad("c"),
                open: true
            },
            Next::Resolve("b".into())
        ]
    );
}

#[test]
fn one_rule_does_not_open_hundreds_of_incidents() {
    let names: Vec<String> = (0..300).map(|i| format!("q{i}")).collect();
    let all = found(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let steps = next_steps(0, &all, &[], at(0));
    assert_eq!(steps.len(), MAX_INCIDENTS_PER_RULE);
    assert!(matches!(&steps[0], Next::Start { bad, .. } if bad.subject == "q0"));
}

#[test]
fn parameters_must_belong_to_the_kind() {
    for kind in AlertKind::ALL {
        let checked = settings(*kind).checked().unwrap();
        assert_eq!(checked.name, "a");
        assert_eq!(checked.params.limit.is_some(), kind.info().limit.is_some());
        assert_eq!(checked.clone().checked().unwrap(), checked);
        assert_eq!(AlertKind::parse(kind.as_str()), Some(*kind));
    }
    let with = |kind, params| AlertRuleSettings {
        params,
        ..settings(kind)
    };
    let limit = |l| Params {
        limit: Some(l),
        ..Params::default()
    };
    let days = |d| Params {
        days: Some(d),
        ..Params::default()
    };
    let source = Params {
        source: Some("v".into()),
        ..Params::default()
    };
    for wrong in [
        with(AlertKind::NodeSilent, limit(1.0)),
        with(AlertKind::QueueSize, limit(0.0)),
        with(AlertKind::QueueSize, limit(f64::NAN)),
        with(AlertKind::BounceRate, limit(101.0)),
        with(AlertKind::QueueSize, days(3)),
        with(AlertKind::CertificateExpiry, days(0)),
        with(AlertKind::QueueSize, source.clone()),
        AlertRuleSettings {
            name: "a\nb".into(),
            ..settings(AlertKind::NodeSilent)
        },
        AlertRuleSettings {
            for_secs: 86_401,
            ..settings(AlertKind::NodeSilent)
        },
        AlertRuleSettings {
            repeat_secs: Some(899),
            ..settings(AlertKind::NodeSilent)
        },
    ] {
        assert!(wrong.clone().checked().is_err(), "{wrong:?}");
    }
    assert!(with(AlertKind::BounceRate, source).checked().is_ok());
}

#[test]
fn a_silence_needs_a_target_and_an_end() {
    let silence = |rule, subject: Option<&str>, until, reason: &str| {
        NewSilence {
            rule_id: rule,
            subject: subject.map(Into::into),
            until,
            reason: reason.into(),
        }
        .checked(at(0))
    };
    let rule = Some(Uuid::nil());
    let day = 86_400;
    assert!(silence(rule, None, at(60), "r").is_ok());
    assert!(silence(None, Some("n1"), at(30 * day), "r").is_ok());
    assert!(silence(None, Some(" "), at(60), "r").is_err());
    assert!(silence(rule, None, at(0), "r").is_err());
    assert!(silence(rule, None, at(30 * day + 1), "r").is_err());
    assert!(silence(rule, None, at(60), " ").is_err());
}
