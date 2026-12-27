//! Spec 016 US1: a source that is being warmed up takes a limited number of messages.
#![allow(clippy::unwrap_used)]

mod support;

use iris_core::{
    ConfigCatalog, ConfigSnapshot, ResolvedGlobalSettings, ShapingSettings, WarmupSource,
};
use iris_policy::{assemble, diff, render, Entity};
use support::vmta;
use uuid::Uuid;

const REDIS: &str = "redis://127.0.0.1:6379/0";

fn global() -> ResolvedGlobalSettings {
    ResolvedGlobalSettings {
        suppression_redis_url: REDIS.into(),
        ..ResolvedGlobalSettings::default()
    }
}

fn catalog(warm: bool) -> ConfigCatalog {
    let (old, new) = (vmta("old", "192.0.2.1"), vmta("new", "192.0.2.2"));
    let warmups = warm
        .then(|| WarmupSource {
            id: new.id,
            name: new.name.clone(),
            ip: new.ip_address.clone(),
            first_day: 50,
        })
        .into_iter()
        .collect();
    ConfigCatalog {
        vmtas: vec![old, new],
        warmups,
        ..ConfigCatalog::default()
    }
}

fn policy(snapshot: &ConfigSnapshot) -> String {
    let rendered = render(snapshot).unwrap();
    assert!(rendered.is_valid(), "{:?}", rendered.lint_issues);
    rendered.content
}

/// `UPDATE_FIXTURES=1` writes it, for a deliberate change of the policy.
#[test]
fn nothing_changes_without_a_warm_up() {
    let snapshot = assemble(&catalog(false), global());
    let path = "tests/fixtures/without_warmup.lua";
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(path, policy(&snapshot)).unwrap();
    }
    let before = std::fs::read_to_string(path).unwrap();
    assert!(policy(&snapshot) == before, "differs from {path}");
    assert!(!policy(&snapshot).contains("warm"));
    // The revision of configurations without one stays the same.
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(json.get("warmups"), None);
}

#[test]
fn only_the_new_source_is_limited() {
    let snapshot = assemble(&catalog(true), global());
    let id = snapshot.warmups[0].id;
    let c = policy(&snapshot);
    let call = format!("iris_warmup_rates('{id}:192.0.2.2', '48/day,max_burst=2')");
    assert_eq!(c.matches("additional_source_selection_rates").count(), 1);
    assert!(c.contains(&call), "{c}");
    let of_new = c.split("egress_source == 'new'").nth(1).unwrap();
    assert!(of_new.contains(&call));
    assert!(c.contains("conn:query('GET', 'iris:warmup:' .. id)"));
    assert!(c.contains("allow_stale_reads = true"));
    // Without them, a query waits for minutes when Redis is away.
    assert!(c.contains("connect_timeout = '2 seconds'"));
}

#[test]
fn the_rest_of_the_policy_is_the_same() {
    // Without a warm-up, this handler follows the one before it on the same line.
    let lines = |c: String| -> Vec<String> {
        let c = c.replace("end)kumo.on(", "end)\nkumo.on(");
        c.lines().map(String::from).collect()
    };
    let mut ids = catalog(true);
    let with = lines(policy(&assemble(&ids, global())));
    ids.warmups.clear();
    let without = lines(policy(&assemble(&ids, global())));
    let mut rest = with.iter();
    for line in &without {
        assert!(rest.any(|l| l == line), "missing: {line}");
    }
}

#[test]
fn without_redis_the_first_day_stays() {
    let snapshot = assemble(&catalog(true), ResolvedGlobalSettings::default());
    let c = policy(&snapshot);
    assert!(!c.contains("redis.open"));
    assert!(c.contains("iris_warmup_rates("));
}

#[test]
fn traffic_shaping_decides_itself() {
    let shaped = ResolvedGlobalSettings {
        shaping: ShapingSettings {
            enabled: true,
            files: vec!["/etc/shaping.toml".into()],
            ..ShapingSettings::default()
        },
        ..global()
    };
    let snapshot = assemble(&catalog(true), shaped);
    assert_eq!(snapshot.warmups, []);
}

#[test]
fn versions_can_be_compared() {
    let c = catalog(true);
    let with = serde_json::to_value(assemble(&c, global())).unwrap();
    let without = ConfigCatalog {
        warmups: vec![],
        ..c
    };
    let without = serde_json::to_value(assemble(&without, global())).unwrap();
    let found = diff(&without, &with);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].entity, found[0].name.as_str()),
        (Entity::Warmup, "new")
    );
    assert!(!found[0].restorable);
}

#[test]
fn names_cannot_change_the_policy() {
    let mut c = catalog(true);
    let evil = "x' then os.exit() --";
    c.vmtas[1].name = evil.into();
    c.warmups[0] = WarmupSource {
        id: Uuid::nil(),
        name: evil.into(),
        ip: "192.0.2.2".into(),
        first_day: 50,
    };
    assert!(policy(&assemble(&c, global())).contains("iris_warmup_rates("));
}

#[test]
fn a_pinned_group_has_somewhere_to_go() {
    let mut c = catalog(true);
    let members: Vec<_> = c.vmtas.iter().collect();
    c.vmta_groups = vec![support::group("pool", &members)];
    let pinned = ResolvedGlobalSettings {
        pinned_pools: vec!["pool".into()],
        ..global()
    };
    let with = policy(&assemble(&c, pinned.clone()));
    assert!(
        with.contains("local IRIS_PIN_WARMING = { ['new'] = true, }"),
        "{with}"
    );
    c.warmups.clear();
    assert!(!policy(&assemble(&c, pinned)).contains("WARMING"));
}

/// The lookup of suppressions once stopped all incoming mail while Redis was away.
#[test]
fn no_call_waits_for_redis_without_a_limit() {
    let c = policy(&assemble(&catalog(true), global()));
    let calls: Vec<_> = c.lines().filter(|l| l.contains("redis.open")).collect();
    assert_eq!(calls.len(), 2, "{calls:?}");
    for call in calls {
        for limit in ["connect_timeout", "wait_timeout", "response_timeout"] {
            assert!(call.contains(&format!("{limit} = '2 seconds'")), "{call}");
        }
    }
}
