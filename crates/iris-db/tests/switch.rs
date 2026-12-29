//! Spec 033 — a leader that was frozen cannot change a standby later. This needs three real
//! servers with the automatic switch off, so it does not run by itself:
//! `IRIS_TEST_SWITCH=postgres://iris:pw@PRIMARY/iris,IP,IP,IP IRIS_TEST_SWITCH_PASSWORD=…`,
//! with the password of `iris_replication`.

use std::future::ready;

use iris_db::follow::servers;
use iris_db::switch::{One, Servers};

#[tokio::test]
#[ignore = "needs three database servers"]
async fn a_late_leader_changes_nothing() {
    let setup = std::env::var("IRIS_TEST_SWITCH").unwrap();
    let password = std::env::var("IRIS_TEST_SWITCH_PASSWORD").unwrap();
    let (dsn, ips) = setup.split_once(',').unwrap();
    let hosts: Vec<_> = ips.split(',').map(|ip| (ip.to_string(), 5432)).collect();
    let one = |h| One::new(&h, h.options.get_host().parse().unwrap(), &password);
    let all = Servers(servers(dsn, &hosts).unwrap().into_iter().map(one).collect());

    let looks: Vec<_> = all.look_at_all().await.into_iter().flatten().collect();
    assert_eq!(looks.len(), 3);
    let primary = looks.iter().position(|l| l.server.timeline.is_some());
    let (primary, standby) = (primary.unwrap(), (primary.unwrap() + 1) % 3);
    let base = looks[standby].marked;

    let yes = || ready(Ok(()));
    let attached = all.promote(standby, base, yes()).await;
    assert!(attached.unwrap_err().contains("not as it was"));

    // The old leader is allowed, and then sleeps while the next one begins.
    let sleeps = async {
        all.detach(standby).await.unwrap();
        Ok(())
    };
    let late = all.follow(standby, &looks[standby], primary, sleeps).await;
    println!("the late leader got: {}", late.unwrap_err());
    let now = all.look(standby).await.unwrap();
    assert!(now.conninfo.is_empty() && !now.receives);
    all.has(standby).await.unwrap();

    let old = all.promote(standby, base - 1, yes()).await;
    assert!(old.unwrap_err().contains("not as it was"));
    let refused = all.promote(standby, base, ready(Err("no".into()))).await;
    assert_eq!(refused.unwrap_err(), "no");
    assert!(all.look(standby).await.unwrap().server.timeline.is_none());

    all.follow(standby, &looks[standby], primary, yes())
        .await
        .unwrap();
    assert_eq!(
        all.look(standby).await.unwrap().conninfo,
        looks[standby].conninfo
    );
}
