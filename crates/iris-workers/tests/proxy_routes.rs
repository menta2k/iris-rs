//! Spec 021: what a node finds out about its routes. Skips without Postgres.
#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use iris_core::proxy_route::{ProxyRouteRepository, RouteState, SINGLE_NODE};
use iris_core::OutboundRepository;
use iris_db::{
    PgConfigStateRepository, PgNodeRegistryRepository, PgOutboundRepository, PgProxyRouteRepository,
};
use iris_testkit::{base_database_url, TestDb};
use iris_workers::{Job, ProxyRoutesJob};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A kumo-proxy on a host that has only 192.0.2.1, and how many connected.
async fn proxy() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut hello = [0; 3];
                client.read_exact(&mut hello).await.ok()?;
                client.write_all(&[5, 0]).await.ok()?;
                loop {
                    let mut asked = [0; 10];
                    client.read_exact(&mut asked).await.ok()?;
                    let status = u8::from(asked[1] != 2 || asked[4..8] != [192, 0, 2, 1]);
                    let reply = [5, status, 0, 1, 0, 0, 0, 0, 0, 0];
                    client.write_all(&reply).await.ok()?;
                }
                #[allow(unreachable_code)]
                Some(())
            });
        }
    });
    (address, count)
}

struct Fixture {
    db: TestDb,
    repo: Arc<PgProxyRouteRepository>,
}

impl Fixture {
    async fn new() -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        let repo = Arc::new(PgProxyRouteRepository::new(db.pool().clone()));
        Some(Self { db, repo })
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(self.db.pool()).await.unwrap();
    }

    /// Runs the job of a node and gives its report.
    async fn found(&self, node: &str, cluster: bool) -> Vec<(String, RouteState)> {
        let pool = self.db.pool().clone();
        let vmtas = Arc::new(PgOutboundRepository::new(pool.clone()));
        let applied = Arc::new(PgConfigStateRepository::new(pool.clone()));
        let nodes = cluster.then(|| Arc::new(PgNodeRegistryRepository::new(pool)) as _);
        let job = ProxyRoutesJob::new(node.into(), vmtas, applied, nodes, self.repo.clone());
        job.tick().await.unwrap();
        let all = self.repo.list().await.unwrap();
        all.into_iter()
            .filter(|r| r.node_id == node)
            .map(|r| (r.check.ip, r.check.state))
            .collect()
    }
}

fn row(ip: &str, state: RouteState) -> (String, RouteState) {
    (ip.to_string(), state)
}

#[tokio::test]
async fn each_node_reports_its_own_routes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.exec(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain, owner_node) VALUES
             ('a', '192.0.2.1', 'a.test', 'n1'), ('b', '192.0.2.2', 'b.test', 'n1'),
             ('c', '127.0.0.1', 'c.test', 'n2'), ('d', '192.0.2.4', 'd.test', 'n2')",
    )
    .await;
    assert!(f.found("n1", true).await.is_empty(), "not registered yet");
    let (address, connections) = proxy().await;
    f.exec(&format!(
        r#"INSERT INTO cluster_nodes (node_id, status, hostname, spool_paths, proxy_endpoint) VALUES
             ('n1', 'active', 'n1', '{{"data": "/d", "meta": "/m"}}', '{address}'), ('n2', 'active', 'n2', '{{"data": "/d", "meta": "/m"}}', NULL)"#
    ))
    .await;
    use RouteState::{AddressMissing, NoProxy, Unreachable, Works};
    assert_eq!(
        f.found("n2", true).await,
        [
            row("127.0.0.1", Works),
            row("192.0.2.1", Works),
            row("192.0.2.2", AddressMissing),
            row("192.0.2.4", AddressMissing),
        ]
    );
    assert_eq!(connections.load(Ordering::SeqCst), 3);
    let n1 = f.found("n1", true).await;
    assert_eq!(n1[0], row("127.0.0.1", NoProxy));
    assert_eq!(n1[3], row("192.0.2.4", NoProxy));

    f.exec("UPDATE cluster_nodes SET proxy_endpoint = '127.0.0.1:1' WHERE node_id = 'n1'")
        .await;
    let n2 = f.found("n2", true).await;
    assert_eq!(
        n2[1..3],
        [row("192.0.2.1", Unreachable), row("192.0.2.2", Unreachable)]
    );
}

#[tokio::test]
async fn without_a_cluster_only_configured_proxies_are_checked() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (address, _) = proxy().await;
    f.exec(&format!(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain, proxy_server) VALUES
             ('a', '192.0.2.1', 'a.test', '{address}'), ('b', '192.0.2.2', 'b.test', NULL)"
    ))
    .await;
    let found = f.found(SINGLE_NODE, false).await;
    assert_eq!(found, [row("192.0.2.1", RouteState::Works)]);
}

#[tokio::test]
async fn it_checks_what_is_applied_and_what_waits_for_apply() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (address, _) = proxy().await;
    let vmta = |name: &str, ip: &str, proxy: &str| {
        format!(
            "INSERT INTO vmtas (name, ip_address, ehlo_domain, proxy_server)
             VALUES ('{name}', '{ip}', 'a.test', '{proxy}')"
        )
    };
    f.exec(&vmta("a", "192.0.2.1", "127.0.0.1:1")).await;
    let pool = f.db.pool().clone();
    let vmtas = PgOutboundRepository::new(pool).list_vmtas().await.unwrap();
    let applied = iris_core::ConfigSnapshot {
        vmtas,
        ..Default::default()
    };
    sqlx::query("UPDATE config_state SET snapshot = $1::jsonb")
        .bind(serde_json::to_string(&applied).unwrap())
        .execute(f.db.pool())
        .await
        .unwrap();
    // Not applied yet: a proxy that works, and a new address.
    f.exec("DELETE FROM vmtas").await;
    f.exec(&vmta("a", "192.0.2.1", &address)).await;
    f.exec(&vmta("b", "192.0.2.2", &address)).await;
    f.found(SINGLE_NODE, false).await;
    let mut found: Vec<_> = f.repo.list().await.unwrap();
    found.sort_by_key(|r| (!r.check.in_use, r.check.ip.clone()));
    let found: Vec<_> = found
        .into_iter()
        .map(|r| (r.check.in_use, r.check.ip, r.check.state))
        .collect();
    let row = |used, ip: &str, state| (used, ip.to_string(), state);
    assert_eq!(
        found,
        [
            row(true, "192.0.2.1", RouteState::Unreachable),
            row(false, "192.0.2.1", RouteState::Works),
            row(false, "192.0.2.2", RouteState::AddressMissing),
        ]
    );
}
