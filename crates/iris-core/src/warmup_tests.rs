use super::*;

fn at(hours: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_800_000_000, 0).unwrap() + Duration::hours(hours)
}

fn schedule() -> WarmupSchedule {
    WarmupSchedule {
        id: Uuid::nil(),
        vmta_id: Some(Uuid::nil()),
        vmta_name: Some("new".into()),
        ip: Some("192.0.2.1".into()),
        warmed_ip: Some("192.0.2.1".into()),
        plan: vec![50, 100, 200],
        stage: 1,
        stage_since: Some(at(0)),
        status: WarmupStatus::Active,
        pause_reason: None,
        paused_by_iris: false,
        auto_resume: false,
        limits: RateLimits::default(),
        signals_since: None,
        good_since: None,
        updated_at: at(0),
    }
}

fn sent(delivered: i64, bounced: i64, deferred: i64, complained: i64) -> Signals {
    Signals {
        counts: Counts {
            delivered,
            bounced,
            deferred,
            complained,
            attempts_since: delivered + bounced,
            expired: 0,
        },
        deferrals_known: true,
        complaints_known: true,
        listed: vec![],
    }
}

fn listed(since: DateTime<Utc>) -> Signals {
    Signals {
        listed: vec![("zen.example".into(), since)],
        ..Signals::default()
    }
}

#[test]
fn plans_are_checked() {
    for (plan, ok) in [
        (vec![], false),
        (vec![1], true),
        (vec![50, 50, 60], true),
        (vec![50, 49], false),
        (vec![0], false),
        (vec![100_000_001], false),
        (vec![100_000_000; 90], true),
        (vec![5; 91], false),
    ] {
        assert_eq!(check_plan(&plan).is_ok(), ok, "{plan:?}");
    }
}

#[test]
fn proposed_plans_can_be_used() {
    for (target, days) in [
        (1, 1),
        (30, 5),
        (50, 3),
        (100_000, 30),
        (100_000_000, 90),
        (7_777, 2),
    ] {
        let plan = propose_plan(target, days).unwrap();
        check_plan(&plan).unwrap();
        assert_eq!((plan.len(), *plan.last().unwrap()), (days, target));
    }
    let plan = propose_plan(50_000, 4).unwrap();
    assert_eq!(plan, [50, 500, 5_000, 50_000]);
    assert!(propose_plan(0, 5).is_err());
    assert!(propose_plan(100, 0).is_err());
    assert!(propose_plan(100, 91).is_err());
}

#[test]
fn rates_must_be_possible() {
    let settings = |max_bounce_rate| WarmupSettings {
        vmta_id: Uuid::nil(),
        plan: vec![50],
        auto_resume: false,
        limits: RateLimits {
            max_bounce_rate,
            ..RateLimits::default()
        },
    };
    assert!(settings(1.0).checked().is_ok());
    for bad in [0.0, -0.1, 1.1, f64::NAN] {
        assert!(settings(bad).checked().is_err(), "{bad}");
    }
}

/// The most that all nodes send within 24 hours.
fn most(limit: &str, nodes: i64) -> i64 {
    let (rate, burst) = limit.split_once("/day,max_burst=").unwrap();
    (rate.parse::<i64>().unwrap() + burst.parse::<i64>().unwrap()) * nodes
}

#[test]
fn all_nodes_together_stay_within_the_number() {
    assert_eq!(node_limit(500, 1), "480/day,max_burst=20");
    assert_eq!(node_limit(500, 3), "160/day,max_burst=6");
    for (daily, nodes) in [(2, 1), (3, 1), (50, 1), (50, 3), (99_999, 7)] {
        let most = most(&node_limit(daily, nodes), i64::try_from(nodes).unwrap());
        assert!(most <= i64::from(daily), "{daily} on {nodes}: {most}");
    }
    // Without a cluster there is one node, and KumoMTA has no limit of zero.
    assert_eq!(node_limit(1, 0), "1/day,max_burst=1");
}

#[test]
fn the_next_day_begins_after_24_hours() {
    let now = schedule();
    let good = sent(100, 0, 0, 0);
    assert_eq!(next_step(&now, &good, true, at(23)), None);

    let step = next_step(&now, &good, true, at(25)).unwrap();
    assert_eq!((step.next.stage, step.next.daily_limit()), (2, Some(200)));
    assert_eq!(
        step.next.stage_since,
        Some(at(24)),
        "days do not get longer"
    );
    assert_eq!(step.event.unwrap().0, "next_day");

    let step = next_step(&now, &good, true, at(100)).unwrap();
    assert_eq!(step.next.stage, 2, "no day is skipped");
    assert_eq!(step.next.stage_since, Some(at(100)));
}

#[test]
fn after_the_last_day_it_is_completed() {
    let now = WarmupSchedule {
        stage: 2,
        ..schedule()
    };
    let step = next_step(&now, &Signals::default(), true, at(24)).unwrap();
    assert_eq!(step.next.status, WarmupStatus::Completed);
    assert_eq!(step.event.unwrap().0, "completed");
}

#[test]
fn days_do_not_pass_before_the_limit_is_in_force() {
    let now = WarmupSchedule {
        stage: 0,
        stage_since: None,
        ..schedule()
    };
    let none = Signals::default();
    assert_eq!(next_step(&now, &none, false, at(50)), None);
    let step = next_step(&now, &none, true, at(50)).unwrap();
    assert_eq!((step.next.stage_since, step.event), (Some(at(50)), None));
    // The warm-up was taken out of the configuration, for example by a restore.
    let step = next_step(&step.next, &none, false, at(51)).unwrap();
    assert_eq!((step.next.stage_since, step.next.stage), (None, 0));
}

#[test]
fn bad_signals_pause_and_go_back_a_day() {
    let now = schedule();
    for (signals, part) in [
        (listed(at(-1)), "It is on zen.example."),
        (sent(90, 10, 0, 0), "10% of 100 messages bounced"),
        (sent(100, 0, 50, 0), "33.33% of 150 attempts were deferred"),
        (sent(1_000, 0, 0, 2), "0.2% of 1000 delivered messages"),
    ] {
        let step = next_step(&now, &signals, true, at(1)).unwrap();
        let next = step.next;
        assert_eq!(next.status, WarmupStatus::Paused);
        assert!(next.paused_by_iris);
        assert_eq!((next.stage, next.stage_since), (0, Some(at(1))));
        let reason = next.pause_reason.unwrap();
        assert!(reason.contains(part), "{reason}");
        let (kind, detail) = step.event.unwrap();
        assert_eq!(kind, "paused");
        assert!(detail.ends_with("Back to day 1."), "{detail}");
    }
}

#[test]
fn little_mail_and_single_complaints_say_nothing() {
    let now = schedule();
    let unknown = Signals {
        deferrals_known: false,
        complaints_known: false,
        ..sent(1_000, 0, 900, 500)
    };
    for signals in [
        sent(50, 49, 0, 0),
        sent(100, 0, 0, 1),
        sent(96, 4, 20, 0),
        unknown,
    ] {
        assert_eq!(next_step(&now, &signals, true, at(1)), None, "{signals:?}");
    }
}

#[test]
fn what_a_person_accepted_does_not_pause_again() {
    let paused = WarmupSchedule {
        status: WarmupStatus::Paused,
        paused_by_iris: true,
        pause_reason: Some("It is on zen.example.".into()),
        ..schedule()
    };
    let now = resumed(&paused, Some(at(5)), at(5));
    assert_eq!(now.status, WarmupStatus::Active);
    assert_eq!((now.stage, now.stage_since), (1, Some(at(5))));
    assert_eq!(now.pause_reason, None);
    assert_eq!(next_step(&now, &listed(at(4)), true, at(6)), None);
    assert!(next_step(&now, &listed(at(6)), true, at(7)).is_some());
}

#[test]
fn a_pause_by_iris_ends_by_itself_only_if_wanted() {
    let paused = WarmupSchedule {
        status: WarmupStatus::Paused,
        paused_by_iris: true,
        auto_resume: true,
        ..schedule()
    };
    let good = Signals::default();
    let since = next_step(&paused, &good, true, at(1)).unwrap().next;
    assert_eq!(since.good_since, Some(at(1)));
    assert_eq!(next_step(&since, &good, true, at(48)), None);
    let step = next_step(&since, &good, true, at(49)).unwrap();
    assert_eq!(step.next.status, WarmupStatus::Active);
    assert_eq!(step.event.unwrap().0, "resumed");

    let bad = next_step(&since, &listed(at(-90)), true, at(49)).unwrap();
    assert_eq!(
        (bad.next.good_since, bad.event),
        (None, None),
        "it starts again"
    );

    let by_hand = WarmupSchedule {
        paused_by_iris: false,
        ..since.clone()
    };
    assert_eq!(next_step(&by_hand, &good, true, at(500)), None);
    let not_wanted = WarmupSchedule {
        auto_resume: false,
        ..since
    };
    assert_eq!(next_step(&not_wanted, &good, true, at(500)), None);
}

#[test]
fn mail_of_the_hour_of_a_resume_does_not_count() {
    let half_past = at(0) - Duration::seconds(at(0).timestamp() % 3_600) + Duration::minutes(30);
    let now = WarmupSchedule {
        signals_since: Some(half_past),
        ..schedule()
    };
    let next_hour = half_past + Duration::minutes(30);
    assert_eq!(signals_from(Some(&now), half_past), next_hour);
    let later = half_past + Duration::days(3);
    assert_eq!(signals_from(Some(&now), later), later - Duration::days(1));
    assert_eq!(signals_from(None, later), later - Duration::days(1));
}

#[test]
fn another_address_begins_with_the_first_day() {
    let moved = WarmupSchedule {
        ip: Some("192.0.2.2".into()),
        signals_since: None,
        ..schedule()
    };
    // Also if the old address is bad.
    let step = next_step(&moved, &listed(at(1)), true, at(2)).unwrap();
    assert_eq!(step.event.unwrap().0, "changed");
    assert_eq!((step.next.stage, step.next.stage_since), (0, None));
    assert_eq!(step.next.daily_limit(), Some(50));
    assert_eq!(step.next.warmed_ip, moved.ip);
    let after = next_step(&step.next, &listed(at(1)), true, at(3)).unwrap();
    assert_eq!(after.next.stage_since, Some(at(3)), "it is no news");

    for (by_iris, status) in [(true, WarmupStatus::Active), (false, WarmupStatus::Paused)] {
        let paused = WarmupSchedule {
            status: WarmupStatus::Paused,
            paused_by_iris: by_iris,
            ..moved.clone()
        };
        let step = next_step(&paused, &Signals::default(), true, at(2)).unwrap();
        assert_eq!(step.next.status, status, "a person's pause stays");
    }
}

#[test]
fn nothing_is_paused_that_is_not_in_force() {
    let now = WarmupSchedule {
        stage_since: None,
        ..schedule()
    };
    assert_eq!(next_step(&now, &listed(at(0)), false, at(1)), None);
    assert!(next_step(&now, &listed(at(0)), true, at(1)).is_some());
}
