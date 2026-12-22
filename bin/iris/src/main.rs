//! iris — the control-plane binary (T031). Loads config, applies migrations,
//! builds the API router and the worker supervisor, and serves HTTP.
//!
//! Domain handlers and the 13 concrete workers are registered per user story;
//! this wires the foundation so the process boots in stub mode.

use std::sync::Arc;
use std::time::Duration;

use iris_api::{build_router, AppState, Services};
use iris_auth::AuthService;
use iris_cluster::{Leadership, PermanentLeader, RaftNode};
use iris_config::Config;
use iris_db::{
    PgAcmeRepository, PgAuditRepository, PgBounceRepository, PgClassificationRepository,
    PgConfigStateRepository, PgDashboardRepository, PgDkimRepository, PgDmarcRepository,
    PgEventProcessorRepository, PgFeedbackRepository, PgGlobalSettingsRepository,
    PgInboundRepository, PgInjectionRepository, PgMailRepository, PgMonitorRepository,
    PgMonitoringRepository, PgOutboundRepository, PgRetentionRepository, PgRoleRepository,
    PgRspamdRepository, PgSuppressionRepository, PgTlsPolicyRepository, PgUserRepository,
    PgWorkerErrorRepository,
};
use iris_mta::StubMta;
use iris_policy::PolicyService;
use iris_redis::{Consumer, SuppressionCache};
use iris_secrets::Cipher;
use iris_workers::{
    DbErrorSink, IngestSettings, LogIngestor, LogStreamWorker, MailEventSink, Supervisor,
};
use tracing_subscriber::EnvFilter;

/// A fixed, well-known AES key used ONLY when `auth.dev_bypass` is set and no
/// real key is configured — never in production (config validation requires a
/// real key otherwise).
const DEV_SECRET_KEY_HEX: &str = "00000000000000000000000000000000000000000000000000000000000000de";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config_path = parse_config_arg();
    let cfg = Config::load(config_path.as_deref())?;

    init_tracing(&cfg.log.level);
    tracing::info!(
        "starting iris-rs (stub mode: kumomta={}, rspamd={})",
        cfg.kumomta.stub,
        cfg.rspamd.stub
    );

    // Cluster coordination (spec 002-cluster-ha, T016). Disabled by default ⇒ the
    // permanent-leader shim (single-node, unchanged). Enabled ⇒ the openraft node,
    // which serves authenticated inter-node RPC on `cluster.bind`. The apply-path
    // fencing that consumes this handle is wired later (T033); here we only make
    // the node run and expose a shared `Arc<dyn Leadership>`.
    // `_cluster_node` is held for the process lifetime so the Raft task and its
    // RPC server keep running (it is dropped only at shutdown).
    let (leadership, _cluster_node) = build_leadership(&cfg).await?;
    {
        let st = leadership.state();
        tracing::info!(
            "cluster: enabled={} node={} role={:?} term={}",
            cfg.cluster.enabled,
            st.node_id,
            st.role,
            st.term
        );
    }

    // Storage + migrations (fail fast — constitution Principle VIII).
    let pool = iris_db::connect(
        &cfg.data.database.dsn,
        cfg.data.database.max_conns,
        cfg.data.database.min_conns,
        cfg.data.database.conn_max_lifetime,
    )
    .await?;
    if cfg.data.database.migrate_on_start {
        iris_db::run_migrations(&pool).await?;
    }

    // Repositories + secret cipher.
    let users = Arc::new(PgUserRepository::new(pool.clone()));
    let roles = Arc::new(PgRoleRepository::new(pool.clone()));
    let audit = Arc::new(PgAuditRepository::new(pool.clone()));
    let outbound = Arc::new(PgOutboundRepository::new(pool.clone()));
    let config_state = Arc::new(PgConfigStateRepository::new(pool.clone()));
    let mail = Arc::new(PgMailRepository::new(pool.clone()));
    let worker_errors = Arc::new(PgWorkerErrorRepository::new(pool.clone()));
    // Deliverability repositories. The suppression cache is best-effort: without
    // Redis the DB mirror is authoritative.
    let supp_cache = match redis_connect(&cfg).await {
        Ok(conn) => Some(SuppressionCache::new(conn)),
        Err(e) => {
            tracing::warn!("suppression cache disabled: redis unavailable ({e})");
            None
        }
    };
    let dkim = Arc::new(PgDkimRepository::new(pool.clone()));
    let suppressions = Arc::new(PgSuppressionRepository::new(pool.clone(), supp_cache));
    let tls = Arc::new(PgTlsPolicyRepository::new(pool.clone()));
    let bounces = Arc::new(PgBounceRepository::new(pool.clone()));
    let feedback = Arc::new(PgFeedbackRepository::new(pool.clone()));
    let dmarc = Arc::new(PgDmarcRepository::new(pool.clone()));
    let inbound = Arc::new(PgInboundRepository::new(pool.clone()));
    let rspamd = Arc::new(PgRspamdRepository::new(pool.clone()));
    let monitoring = Arc::new(PgMonitoringRepository::new(pool.clone()));
    let mailbox_fetcher = Arc::new(iris_monitoring::StubFetcher::new());
    let cipher = build_cipher(&cfg)?;

    // Auth service.
    let auth = Arc::new(AuthService::new(
        users.clone(),
        roles.clone(),
        audit.clone(),
        cipher,
        cfg.auth.session_token_secret.clone(),
        cfg.auth.session_ttl,
    ));

    // Policy service MTA adapter: the in-memory stub by default, or the live
    // `kumod` driver (writes the policy file + runs the reload/restart hooks)
    // when `kumomta.stub = false`.
    let mta: Arc<dyn iris_mta::MtaAdapter> = if cfg.kumomta.stub {
        let has_restart_hook =
            !cfg.kumomta.restart_command.is_empty() || !cfg.kumomta.restart_url.is_empty();
        Arc::new(StubMta::new(
            cfg.kumomta.config_path.clone(),
            has_restart_hook,
        ))
    } else {
        Arc::new(iris_mta::LiveKumoMta::new(
            cfg.kumomta.config_path.clone(),
            iris_mta::Hook {
                url: cfg.kumomta.reload_url.clone(),
                command: cfg.kumomta.reload_command.clone(),
            },
            iris_mta::Hook {
                url: cfg.kumomta.restart_url.clone(),
                command: cfg.kumomta.restart_command.clone(),
            },
        ))
    };
    let policy = Arc::new(
        PolicyService::new(outbound.clone(), config_state, audit.clone(), mta.clone())
            .with_deliverability(dkim.clone(), tls.clone())
            .with_inbound(inbound.clone())
            .with_log_hook_url(cfg.kumomta.log_hook_url.clone())
            .with_rspamd_url(if cfg.rspamd.stub {
                String::new()
            } else {
                cfg.rspamd.base_url.clone()
            }),
    );

    // US1/FR-001: kumod delivers from the applied on-disk policy, independent of
    // iris-rs and Postgres. Surface the policy path at startup so a missing
    // applied policy is visible rather than silently leaving kumod without config.
    if cfg.kumomta.stub {
        tracing::debug!(policy_path = %cfg.kumomta.config_path, "stub MTA: applied-policy path not written to disk");
    } else if std::path::Path::new(&cfg.kumomta.config_path).exists() {
        tracing::info!(policy_path = %cfg.kumomta.config_path, "kumod applied-policy present");
    } else {
        tracing::warn!(policy_path = %cfg.kumomta.config_path, "kumod applied-policy not found — apply config to generate it");
    }

    let global_settings = Arc::new(PgGlobalSettingsRepository::new(pool.clone()));
    let classifications = Arc::new(PgClassificationRepository::new(pool.clone()));
    let event_processors = Arc::new(PgEventProcessorRepository::new(pool.clone()));
    let retention = Arc::new(PgRetentionRepository::new(pool.clone()));
    let monitor = Arc::new(PgMonitorRepository::new(pool.clone()));
    let acme = Arc::new(PgAcmeRepository::new(pool.clone()));
    let dashboard = Arc::new(PgDashboardRepository::new(pool.clone()));
    let cert_manager = Arc::new(iris_acme::StubCertManager::default());
    let notifier = Arc::new(iris_core::StubNotifier::new());
    // Injection auth is wrapped in a Valkey write-through cache so the `/inject`
    // hot path authenticates without a synchronous Postgres read — injection keeps
    // working for known credentials during a Postgres outage (US1 / research D6).
    // If Redis is unavailable we fall back to the bare Postgres repo (unchanged).
    let injection: Arc<dyn iris_core::repo::InjectionRepository> = {
        let pg = Arc::new(PgInjectionRepository::new(pool.clone()));
        match redis_connect(&cfg).await {
            Ok(conn) => Arc::new(iris_api::CachingInjectionRepository::new(
                pg,
                Arc::new(iris_redis::RedisInjectionAuthCache::new(conn)),
            )),
            Err(e) => {
                tracing::warn!("injection auth cache disabled: redis unavailable ({e})");
                pg
            }
        }
    };

    // Bootstrap the first owner from env on an empty DB (spec FR-009).
    if let (Ok(email), Ok(password)) = (
        std::env::var("IRIS_BOOTSTRAP_ADMIN_EMAIL"),
        std::env::var("IRIS_BOOTSTRAP_ADMIN_PASSWORD"),
    ) {
        auth.ensure_bootstrap_owner(&email, &password).await?;
    }

    // Worker supervisor: failures persist to the worker_error_logs hypertable.
    let supervisor = Supervisor::new(
        Arc::new(DbErrorSink::new(worker_errors.clone())),
        Duration::from_secs(1),
    );

    // API.
    let services = Services {
        auth,
        users,
        roles,
        audit,
        outbound,
        policy,
        mail: mail.clone(),
        worker_errors,
        dkim,
        suppressions,
        tls,
        bounces,
        feedback,
        dmarc,
        inbound,
        rspamd,
        monitoring,
        mailbox_fetcher,
        global_settings,
        classifications,
        event_processors,
        retention,
        monitor,
        acme,
        dashboard,
        mta,
        cert_manager,
        notifier,
        injection,
        leadership: leadership.clone(),
        config_epoch: Arc::new(iris_db::PgEpochStore::new(pool.clone())),
        buffer_probe: Arc::new(ClusterBufferProbe {
            conn: redis_connect(&cfg).await.ok(),
            pool: pool.clone(),
        }),
        cluster_enabled: cfg.cluster.enabled,
    };
    let state = AppState::with_services(
        cfg.auth.session_token_secret.clone(),
        cfg.auth.dev_bypass,
        services,
    );

    // Log-stream worker: ingest KumoMTA logs from Redis → mail_records + live SSE.
    // Best-effort: if Redis is unavailable the control plane still serves.
    spawn_log_stream(&cfg, &supervisor, mail, state.events.clone()).await;

    let app = build_router(state);

    let addr = normalize_addr(&cfg.server.http.addr);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("HTTP listening on {addr}");
    axum_serve(listener, app).await?;
    Ok(())
}

async fn axum_serve(listener: tokio::net::TcpListener, app: axum::Router) -> std::io::Result<()> {
    axum::serve(listener, app).await
}

/// Bridges ingested mail-record events to the SSE broadcast topic.
struct SseMailSink {
    events: tokio::sync::broadcast::Sender<String>,
}

impl MailEventSink for SseMailSink {
    fn publish(&self, json: String) {
        let _ = self.events.send(json);
    }
}

/// Select the cluster coordination layer by `cluster.enabled` (spec T016).
///
/// * disabled (default) ⇒ the [`PermanentLeader`] shim; no node, no RPC server.
/// * enabled ⇒ start the openraft [`RaftNode`], spawn its authenticated RPC
///   server on `cluster.bind`, bootstrap membership (idempotent), and return its
///   [`Leadership`] handle. The returned `RaftNode` must be kept alive.
async fn build_leadership(cfg: &Config) -> anyhow::Result<(Arc<dyn Leadership>, Option<RaftNode>)> {
    if !cfg.cluster.enabled {
        let node_id = if cfg.cluster.node_id.trim().is_empty() {
            "iris-1".to_string()
        } else {
            cfg.cluster.node_id.clone()
        };
        let shim: Arc<dyn Leadership> = Arc::new(PermanentLeader::new(node_id));
        return Ok((shim, None));
    }

    let node = RaftNode::start(&cfg.cluster).await?;

    // Serve node-to-node Raft RPC (append-entries/vote/snapshot), HMAC-authenticated.
    let router = node.rpc_router();
    let bind = normalize_addr(&cfg.cluster.bind);
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!("cluster Raft RPC listening on {bind}");
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            tracing::error!("cluster RPC server stopped: {e}");
        }
    });

    // Bootstrap the configured membership (idempotent — a no-op once formed).
    node.initialize().await?;

    let leadership = node.leadership();
    Ok((leadership, Some(node)))
}

/// Build a Redis connection URL from the configured address/password/db.
/// Event-buffer probe (T028): Postgres liveness + the primary ingest stream's
/// pending (unacked) depth. Best-effort — any failure reads as unreachable/zero.
struct ClusterBufferProbe {
    conn: Option<iris_redis::IrisConn>,
    pool: sqlx::PgPool,
}

#[async_trait::async_trait]
impl iris_api::BufferProbe for ClusterBufferProbe {
    async fn status(&self) -> iris_api::BufferStatus {
        let postgres_reachable = sqlx::query("SELECT 1").execute(&self.pool).await.is_ok();
        let backlog = match &self.conn {
            Some(c) => iris_redis::streams::backlog(c, "iris.mail.events", "iris")
                .await
                .unwrap_or_default(),
            None => iris_redis::streams::Backlog::default(),
        };
        iris_api::BufferStatus {
            pending_count: backlog.pending,
            oldest_pending_age_seconds: backlog.oldest_age_secs,
            postgres_reachable,
        }
    }
}

fn redis_url(cfg: &Config) -> String {
    let r = &cfg.data.redis;
    if !cfg.kumomta.log_stream_redis_url.is_empty() {
        return cfg.kumomta.log_stream_redis_url.clone();
    }
    if r.password.is_empty() {
        format!("redis://{}/{}", r.addr, r.db)
    } else {
        format!("redis://:{}@{}/{}", r.password, r.addr, r.db)
    }
}

/// Build the seed node URLs for cluster mode: `addr` is a comma-separated list
/// of `host:port` entries. Cluster uses a single keyspace (db 0), so no db
/// suffix is appended.
fn redis_cluster_nodes(cfg: &Config) -> Vec<String> {
    let r = &cfg.data.redis;
    r.addr
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|host| {
            if r.password.is_empty() {
                format!("redis://{host}")
            } else {
                format!("redis://:{}@{host}", r.password)
            }
        })
        .collect()
}

/// Connect to Redis honouring the configured mode: single-node (default) or
/// Redis/Valkey Cluster when `data.redis.cluster` is set.
async fn redis_connect(cfg: &Config) -> Result<iris_redis::IrisConn, iris_core::DomainError> {
    if cfg.data.redis.cluster {
        iris_redis::connect_cluster(redis_cluster_nodes(cfg)).await
    } else {
        iris_redis::connect(&redis_url(cfg)).await
    }
}

/// Spawn the supervised log-stream worker. Best-effort: logs and returns if
/// Redis cannot be reached, so a stub deployment still serves the API.
async fn spawn_log_stream(
    cfg: &Config,
    supervisor: &Supervisor,
    mail: Arc<PgMailRepository>,
    events: tokio::sync::broadcast::Sender<String>,
) {
    let conn = match redis_connect(cfg).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("log-stream worker disabled: redis unavailable ({e})");
            return;
        }
    };
    let consumer_name = if cfg.data.redis.consumer_name.is_empty() {
        "iris-1".to_string()
    } else {
        cfg.data.redis.consumer_name.clone()
    };
    let consumer =
        match Consumer::connect(conn.clone(), "iris.mail.events", "iris", consumer_name).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("log-stream worker disabled: consumer group error ({e})");
                return;
            }
        };
    let suppressor = Arc::new(SuppressionCache::new(conn));
    let sink: Arc<dyn MailEventSink> = Arc::new(SseMailSink { events });
    let ingestor = LogIngestor::new(mail, suppressor, IngestSettings::default()).with_events(sink);
    supervisor.spawn(Arc::new(LogStreamWorker::new(consumer, ingestor)));
    tracing::info!("log-stream worker started");
}

/// Build the secret cipher from the configured hex key, falling back to a fixed
/// dev key only under `dev_bypass` (config validation forbids an empty key
/// otherwise).
fn build_cipher(cfg: &Config) -> anyhow::Result<Cipher> {
    let hex = if cfg.auth.secret_key.trim().is_empty() && cfg.auth.dev_bypass {
        tracing::warn!("auth.dev_bypass: using an insecure built-in secret key (dev only)");
        DEV_SECRET_KEY_HEX
    } else {
        cfg.auth.secret_key.trim()
    };
    Ok(Cipher::from_hex_key(hex)?)
}

fn parse_config_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--config" || a == "-config" {
            return args.next();
        }
        if let Some(v) = a.strip_prefix("--config=") {
            return Some(v.to_string());
        }
    }
    None
}

/// Normalize a `":8080"`-style bind into a concrete socket address.
fn normalize_addr(addr: &str) -> String {
    if let Some(rest) = addr.strip_prefix(':') {
        format!("0.0.0.0:{rest}")
    } else {
        addr.to_string()
    }
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(format!(
            "iris={level},iris_api={level},iris_db={level},tower_http={level}"
        ))
    });
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
