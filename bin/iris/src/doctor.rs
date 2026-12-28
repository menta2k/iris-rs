//! `iris doctor` — a one-shot health diagnostic over the control plane's
//! dependencies, assembled into an [`iris_doctor::Report`].
//!
//! It probes, in order: configuration, PostgreSQL/TimescaleDB, Valkey/Redis
//! (incl. cluster state + event backlog), the KumoMTA policy plane (kumod),
//! the optional kumo-proxy and TSA daemons (probed only when configured), the
//! Raft/cluster view (cluster-wide, from the local node's metrics), recent
//! worker errors, and host resources (memory, CPU, disk). Each probe is
//! best-effort and independent — a failure becomes a FAIL/WARN check, never a
//! panic — so the command always produces a report.
//!
//! Scope: this runs on one node and reports that node's view. The cluster check
//! is cluster-wide via peer TCP reachability (it must not start a competing Raft
//! node); the dependency and resource probes are this node's own.

use std::io::IsTerminal;
use std::path::Path;
use std::time::Duration;

use iris_config::Config;
use iris_core::node_services::PolicyUse;
use iris_doctor::{Check, Health, Report};
use iris_mta::inspect;

/// HTTP probe timeout for kumod/proxy/tsa reachability.
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);
/// Bound on each dependency connect so an unreachable Postgres/Valkey makes the
/// command fail fast instead of blocking on client-side connect retries.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// TCP dial timeout when probing a cluster peer's Raft address.
const PEER_DIAL_TIMEOUT: Duration = Duration::from_secs(3);
/// Event-backlog thresholds above which Valkey is reported as degraded (WARN).
const BACKLOG_PENDING_WARN: u64 = 1_000;
const BACKLOG_AGE_WARN_SECS: u64 = 300;
/// Host-resource utilization thresholds (percent used) for WARN/FAIL.
const DISK_WARN_PCT: f64 = 90.0;
const DISK_FAIL_PCT: f64 = 95.0;
const MEM_WARN_PCT: f64 = 85.0;
const MEM_FAIL_PCT: f64 = 95.0;
/// CPU is noisy/instantaneous, so it never fails the command — only WARNs when pegged.
const CPU_WARN_PCT: f64 = 90.0;

/// Run all probes and print the report. Returns the process exit code
/// (non-zero iff any check failed).
pub async fn run(cfg: &Config, json: bool) -> i32 {
    // Connect the shared dependencies once; pass the handles to the probes that
    // need them so we open at most one PG pool and one Redis connection.
    let db = &cfg.data.database;
    let pool_res = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        iris_db::connect(&db.dsn, db.max_conns, db.min_conns, db.conn_max_lifetime),
    )
    .await
    {
        Ok(r) => r,
        Err(_) => Err(iris_core::DomainError::dependency("connect timed out")),
    };
    let pool = pool_res.as_ref().ok();
    let redis = match tokio::time::timeout(CONNECT_TIMEOUT, crate::redis::handle(cfg).get()).await {
        Ok(Ok(c)) => Some(c),
        _ => None,
    };

    let mut checks = vec![
        config_check(cfg),
        postgres_check(&pool_res).await,
        valkey_check(cfg, redis.as_ref()).await,
        kumod_check(cfg).await,
        probe_url_check("kumo-proxy", &cfg.kumomta.proxy_url).await,
        tsa_check(cfg, pool).await,
        cluster_check(cfg).await,
        errors_check(pool).await,
    ];
    // Host resources (local node): memory, CPU, and the disk backing local state.
    checks.extend(resource_checks(cfg).await);

    let node = node_name(cfg);
    let report = Report::new(node, chrono::Utc::now().to_rfc3339(), checks);

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report.to_json()).unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        print!("{}", report.render_text(std::io::stdout().is_terminal()));
    }
    report.exit_code()
}

fn node_name(cfg: &Config) -> String {
    if cfg.cluster.node_id.trim().is_empty() {
        "iris-1".to_string()
    } else {
        cfg.cluster.node_id.clone()
    }
}

/// Config is already loaded and validated by the caller, so this always passes;
/// it records the operating mode so the rest of the report reads in context.
fn config_check(cfg: &Config) -> Check {
    Check::ok("config", "loaded and validated")
        .detail("cluster_enabled", cfg.cluster.enabled.to_string())
        .detail("kumomta_stub", cfg.kumomta.stub.to_string())
        .detail("rspamd_stub", cfg.rspamd.stub.to_string())
        .detail("redis_cluster", cfg.data.redis.cluster.to_string())
}

async fn postgres_check(pool_res: &Result<sqlx::PgPool, iris_core::DomainError>) -> Check {
    let pool = match pool_res {
        Ok(p) => p,
        Err(e) => return Check::fail("postgres", format!("unreachable: {e}")),
    };
    // Liveness.
    if let Err(e) = sqlx::query("SELECT 1").execute(pool).await {
        return Check::fail("postgres", format!("query failed: {e}"));
    }
    let version: Option<String> = sqlx::query_scalar("SELECT version()")
        .fetch_one(pool)
        .await
        .ok();
    let timescale: Option<String> =
        sqlx::query_scalar("SELECT extversion FROM pg_extension WHERE extname = 'timescaledb'")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let migrations: Option<i64> = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(pool)
        .await
        .ok();

    // TimescaleDB is required by the schema (hypertables); its absence is a real
    // problem, so WARN rather than silently pass.
    let mut check = if timescale.is_some() {
        Check::ok("postgres", "reachable")
    } else {
        Check::warn("postgres", "reachable, but TimescaleDB extension not found")
    };
    if let Some(v) = version {
        // Keep just "PostgreSQL <ver>" — the full banner is noisy.
        let short: String = v.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        check = check.detail("server", short);
    }
    if let Some(t) = timescale {
        check = check.detail("timescaledb", t);
    }
    if let Some(m) = migrations {
        check = check.detail("migrations_applied", m.to_string());
    }
    check
}

async fn valkey_check(cfg: &Config, conn: Option<&iris_redis::IrisConn>) -> Check {
    let Some(conn) = conn else {
        return Check::fail("valkey", "unreachable (connection failed)");
    };
    if let Err(e) = iris_redis::health::ping(conn).await {
        return Check::fail("valkey", format!("ping failed: {e}"));
    }

    let mut health = Health::Ok;
    let mut summary = "reachable".to_string();
    let mut details: Vec<(String, String)> = Vec::new();

    if cfg.data.redis.cluster {
        match iris_redis::health::cluster_state(conn).await {
            Ok(state) => {
                details.push(("cluster_state".into(), state.clone()));
                if state != "ok" {
                    health = Health::Fail;
                    summary = format!("cluster_state:{state}");
                }
            }
            Err(e) => {
                health = Health::Warn;
                summary = "reachable, but CLUSTER INFO failed".into();
                details.push(("cluster_state".into(), format!("error: {e}")));
            }
        }
    }

    // Event-ingest backlog (unacked entries waiting on Postgres) + dead-letter depth.
    let backlog = iris_redis::streams::backlog(conn, "iris.mail.events", "iris")
        .await
        .unwrap_or_default();
    details.push(("backlog_pending".into(), backlog.pending.to_string()));
    if let Some(age) = backlog.oldest_age_secs {
        details.push(("oldest_pending_age_s".into(), age.to_string()));
    }
    let deadletter = iris_redis::health::stream_len(conn, "iris.mail.events.deadletter")
        .await
        .unwrap_or(0);
    details.push(("deadletter_depth".into(), deadletter.to_string()));

    let backlog_bad = backlog.pending > BACKLOG_PENDING_WARN
        || backlog.oldest_age_secs.unwrap_or(0) > BACKLOG_AGE_WARN_SECS;
    if backlog_bad && health == Health::Ok {
        health = Health::Warn;
        summary = "reachable, event backlog is high or stale".into();
    }
    if deadletter > 0 && health == Health::Ok {
        health = Health::Warn;
        summary = "reachable, dead-letter stream is non-empty".into();
    }

    let mut check = Check::new("valkey", health, summary);
    for (k, v) in details {
        check = check.detail(k, v);
    }
    check
}

async fn kumod_check(cfg: &Config) -> Check {
    let k = &cfg.kumomta;
    if k.stub {
        return Check::ok("kumod", "stub mode (no live MTA)")
            .detail("policy_path", k.config_path.clone());
    }
    let policy_exists = !k.config_path.is_empty() && Path::new(&k.config_path).exists();
    let reach = http_probe(&k.base_url).await;
    let mut check = match &reach {
        Ok(status) if !policy_exists => {
            Check::warn("kumod", "reachable, but applied policy file is missing")
                .detail("http_status", status.clone())
        }
        Ok(status) => Check::ok("kumod", "reachable").detail("http_status", status.clone()),
        Err(e) => Check::fail("kumod", format!("unreachable: {e}")),
    };
    // Reachable is not enough: it may run the policy that it was installed with.
    if let Some(process) = inspect::running(Path::new("/proc"), &inspect::owners()) {
        let loads = inspect::policy_of(&process.args);
        if reach.is_ok() && inspect::uses(&loads, &k.config_path) == PolicyUse::Other {
            check = Check::fail(
                "kumod",
                "it does not load the policy of Iris: run `sudo iris kumomta install`",
            );
        }
        check = check.detail("loads", loads);
    }
    check = check
        .detail("base_url", k.base_url.clone())
        .detail("policy_path", k.config_path.clone())
        .detail("policy_present", policy_exists.to_string());
    check
}

/// A generic "probe an optional daemon URL" check for kumo-proxy. Empty URL ⇒
/// the daemon is not integrated/managed by iris-rs, reported as OK (nothing to do).
async fn probe_url_check(component: &str, url: &str) -> Check {
    if url.trim().is_empty() {
        return Check::ok(component, "not configured (not integrated with iris-rs)");
    }
    match http_probe(url).await {
        Ok(status) => Check::ok(component, "reachable")
            .detail("url", url.to_string())
            .detail("http_status", status),
        Err(e) => {
            Check::fail(component, format!("unreachable: {e}")).detail("url", url.to_string())
        }
    }
}

async fn tsa_check(cfg: &Config, pool: Option<&sqlx::PgPool>) -> Check {
    let url = cfg.kumomta.tsa_url.trim();
    // Count configured TSA/shaping automation rules (independent of the daemon).
    let rules: Option<i64> = match pool {
        Some(p) => sqlx::query_scalar("SELECT count(*) FROM automation_rules")
            .fetch_one(p)
            .await
            .ok(),
        None => None,
    };

    let mut check = if url.is_empty() {
        Check::ok("tsa", "daemon not configured (not integrated with iris-rs)")
    } else {
        match http_probe(url).await {
            Ok(status) => Check::ok("tsa", "daemon reachable")
                .detail("url", url.to_string())
                .detail("http_status", status),
            Err(e) => Check::fail("tsa", format!("daemon unreachable: {e}"))
                .detail("url", url.to_string()),
        }
    };
    if let Some(n) = rules {
        check = check.detail("automation_rules", n.to_string());
    }
    check
}

async fn cluster_check(cfg: &Config) -> Check {
    if !cfg.cluster.enabled {
        return Check::ok("cluster", "single-node (cluster mode disabled)")
            .detail("node", node_name(cfg));
    }
    // A diagnostic co-located with a running node MUST NOT start its own Raft
    // node (it would collide on the bind port or join as a phantom member). So
    // this probes peers at the network level only: a TCP dial to each peer's
    // configured Raft address. Live leader/term/membership come from the node's
    // own authenticated `/cluster/status` + `/metrics`, not from here.
    let peers = &cfg.cluster.peers;
    let mut reachable = 0usize;
    let mut unreachable: Vec<String> = Vec::new();
    let mut details: Vec<(String, String)> = Vec::new();

    for peer in peers {
        // Each peer is `node_id@host:port`; fall back to the whole string as addr.
        let (name, addr) = peer
            .split_once('@')
            .map_or((peer.as_str(), peer.as_str()), |(n, a)| (n, a));
        let ok = tcp_reachable(addr).await;
        details.push((
            format!("peer:{name}"),
            format!("{addr} — {}", if ok { "reachable" } else { "UNREACHABLE" }),
        ));
        if ok {
            reachable += 1;
        } else {
            unreachable.push(name.to_string());
        }
    }

    let total = peers.len();
    let (health, summary) = if total == 0 {
        (
            Health::Warn,
            "cluster enabled but no peers configured".to_string(),
        )
    } else if reachable == total {
        (
            Health::Ok,
            format!("all {total} peer(s) reachable at their Raft address"),
        )
    } else if reachable == 0 {
        (
            Health::Fail,
            format!("no peers reachable ({total} configured)"),
        )
    } else {
        (
            Health::Warn,
            format!("{reachable}/{total} peer(s) reachable"),
        )
    };

    let mut check = Check::new("cluster", health, summary)
        .detail("node", node_name(cfg))
        .detail("bind", cfg.cluster.bind.clone())
        .detail("peers_configured", total.to_string())
        .detail("peers_reachable", reachable.to_string())
        .detail(
            "note",
            "peer TCP reachability only; leader/term via the node's /cluster/status".to_string(),
        );
    if !unreachable.is_empty() {
        check = check.detail("unreachable", unreachable.join(","));
    }
    for (k, v) in details {
        check = check.detail(k, v);
    }
    check
}

/// TCP-dial `host:port` within [`PEER_DIAL_TIMEOUT`]; `true` iff a connection opens.
async fn tcp_reachable(addr: &str) -> bool {
    matches!(
        tokio::time::timeout(PEER_DIAL_TIMEOUT, tokio::net::TcpStream::connect(addr)).await,
        Ok(Ok(_))
    )
}

async fn errors_check(pool: Option<&sqlx::PgPool>) -> Check {
    let Some(pool) = pool else {
        return Check::warn("errors", "cannot check: Postgres unavailable");
    };
    let last_hour: Option<i64> = sqlx::query_scalar(
        "SELECT count(*) FROM worker_error_logs WHERE occurred_at > now() - interval '1 hour'",
    )
    .fetch_one(pool)
    .await
    .ok();
    let last_day: Option<i64> = sqlx::query_scalar(
        "SELECT count(*) FROM worker_error_logs WHERE occurred_at > now() - interval '24 hours'",
    )
    .fetch_one(pool)
    .await
    .ok();
    let latest: Option<(String, String)> = sqlx::query_as(
        "SELECT worker, error FROM worker_error_logs ORDER BY occurred_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();

    let hour = last_hour.unwrap_or(0);
    let day = last_day.unwrap_or(0);
    let (health, summary) = if hour > 0 {
        (
            Health::Warn,
            format!("{hour} worker error(s) in the last hour"),
        )
    } else if day > 0 {
        (
            Health::Ok,
            format!("{day} worker error(s) in the last 24h, none recent"),
        )
    } else {
        (Health::Ok, "no recent worker errors".to_string())
    };
    let mut check = Check::new("errors", health, summary)
        .detail("last_hour", hour.to_string())
        .detail("last_24h", day.to_string());
    if let Some((worker, error)) = latest {
        // Truncate the message so one giant error can't blow up the report.
        let msg: String = error.chars().take(160).collect();
        check = check.detail("latest", format!("[{worker}] {msg}"));
    }
    check
}

/// GET a URL and return a short status string, or an error if unreachable.
async fn http_probe(url: &str) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    match client.get(url).send().await {
        Ok(resp) => Ok(format!("HTTP {}", resp.status().as_u16())),
        Err(e) => Err(e.to_string()),
    }
}

/// Host-resource checks for the local node: memory, CPU, and the disk backing
/// local state. In a container these reflect the host's view (sysinfo reads
/// `/proc`), which is what an operator inspecting a node wants.
async fn resource_checks(cfg: &Config) -> Vec<Check> {
    use sysinfo::{Disks, System, MINIMUM_CPU_UPDATE_INTERVAL};

    let mut checks = Vec::with_capacity(3);
    let mut sys = System::new();

    // --- Memory ---
    sys.refresh_memory();
    let mem_total = sys.total_memory();
    let mem_avail = sys.available_memory();
    let mem_used = mem_total.saturating_sub(mem_avail);
    let mem_pct = percent(mem_used, mem_total);
    let (health, summary) = if mem_pct >= MEM_FAIL_PCT {
        (
            Health::Fail,
            format!("memory critically high ({mem_pct:.0}% used)"),
        )
    } else if mem_pct >= MEM_WARN_PCT {
        (Health::Warn, format!("memory high ({mem_pct:.0}% used)"))
    } else {
        (Health::Ok, format!("{mem_pct:.0}% used"))
    };
    checks.push(
        Check::new("memory", health, summary)
            .detail("used", human_bytes(mem_used))
            .detail("total", human_bytes(mem_total))
            .detail("available", human_bytes(mem_avail))
            .detail("used_pct", format!("{mem_pct:.1}%")),
    );

    // --- CPU --- utilization needs two samples spaced by the minimum interval.
    sys.refresh_cpu_usage();
    tokio::time::sleep(MINIMUM_CPU_UPDATE_INTERVAL).await;
    sys.refresh_cpu_usage();
    let cpu_pct = f64::from(sys.global_cpu_usage());
    let cores = sys.cpus().len();
    let load = System::load_average();
    let (health, summary) = if cpu_pct >= CPU_WARN_PCT {
        (Health::Warn, format!("CPU busy ({cpu_pct:.0}% utilized)"))
    } else {
        (Health::Ok, format!("{cpu_pct:.0}% utilized"))
    };
    checks.push(
        Check::new("cpu", health, summary)
            .detail("utilization", format!("{cpu_pct:.1}%"))
            .detail("cores", cores.to_string())
            .detail(
                "load_avg",
                format!("{:.2} {:.2} {:.2}", load.one, load.five, load.fifteen),
            ),
    );

    // --- Disk --- the filesystem backing the node's local state (cluster data
    // dir if set, else root), chosen as the mount whose path is the longest
    // prefix of the target.
    let target = disk_target(cfg);
    let disks = Disks::new_with_refreshed_list();
    let chosen = disks
        .list()
        .iter()
        .filter(|d| target.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len());
    let check = match chosen {
        None => Check::warn(
            "disk",
            format!("no filesystem found for {}", target.display()),
        )
        .detail("path", target.display().to_string()),
        Some(d) => {
            let total = d.total_space();
            let avail = d.available_space();
            let used = total.saturating_sub(avail);
            let pct = percent(used, total);
            let (health, summary) = if pct >= DISK_FAIL_PCT {
                (Health::Fail, format!("disk almost full ({pct:.0}% used)"))
            } else if pct >= DISK_WARN_PCT {
                (Health::Warn, format!("disk filling up ({pct:.0}% used)"))
            } else {
                (Health::Ok, format!("{pct:.0}% used"))
            };
            Check::new("disk", health, summary)
                .detail("mount", d.mount_point().display().to_string())
                .detail("used", human_bytes(used))
                .detail("total", human_bytes(total))
                .detail("available", human_bytes(avail))
                .detail("used_pct", format!("{pct:.1}%"))
        }
    };
    checks.push(check);

    checks
}

/// The local path whose filesystem the disk check reports on.
fn disk_target(cfg: &Config) -> std::path::PathBuf {
    let dir = cfg.cluster.data_dir.trim();
    if dir.is_empty() {
        std::path::PathBuf::from("/")
    } else {
        std::path::PathBuf::from(dir)
    }
}

/// `used / total` as a percentage (0.0 when total is 0, to avoid div-by-zero).
fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64) * 100.0
    }
}

/// Format a byte count as a human-readable string (binary units).
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::{human_bytes, percent};

    #[test]
    fn percent_handles_zero_total_without_panicking() {
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(5, 0), 0.0);
    }

    #[test]
    fn percent_computes_ratio() {
        assert!((percent(1, 2) - 50.0).abs() < 1e-9);
        assert!((percent(3, 4) - 75.0).abs() < 1e-9);
        assert_eq!(percent(0, 10), 0.0);
    }

    #[test]
    fn human_bytes_scales_binary_units() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1024), "1.0 KiB");
        assert_eq!(human_bytes(1536), "1.5 KiB");
        assert_eq!(human_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }
}
