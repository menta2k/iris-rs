//! `iris-config` — process configuration (spec FR-048): a YAML file with
//! environment-variable overrides for secrets/connections, read once at startup,
//! with fail-fast validation. A missing file falls back to built-in defaults.
//!
//! Deployment-level *global settings* (stored in the DB, edited in the UI) are a
//! separate layer resolved at render time — see [`global`].

pub mod global;

use std::time::Duration;

use iris_core::DomainError;
use serde::Deserialize;

/// Top-level process configuration.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub data: DataConfig,
    pub auth: AuthConfig,
    pub kumomta: KumoConfig,
    pub rspamd: RspamdConfig,
    pub log: LogConfig,
    pub cluster: ClusterConfig,
    /// Spec 004 US1: outbound VERP return-path rewrite + bounce capture.
    pub verp: VerpConfig,
    /// Spec 004 US2: mass-mailing throughput tuning (throttles, pinning, timeouts).
    pub throughput: ThroughputConfig,
}

/// Mass-mailing throughput tuning (spec 004 US2). All-default renders no extra
/// policy, so the default deployment is unchanged.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ThroughputConfig {
    /// Enable cluster-wide Redis egress throttles (SC-003). Only takes effect when
    /// clustering + the redis seed are configured; single-node is unaffected.
    pub cluster_throttles: bool,
    /// Egress pool names whose source is pinned per message (SC-004).
    pub pinned_pools: Vec<String>,
    /// Per-source connection limit (0 = kumod default).
    pub max_connections_per_source: u32,
    /// Egress-path timeouts (kumod duration strings; empty = kumod default).
    pub connect_timeout: String,
    pub greeting_timeout: String,
    pub mail_from_timeout: String,
    pub rcpt_to_timeout: String,
    pub data_timeout: String,
    pub idle_timeout: String,
    /// Traffic-shaping automation (SC-005): enable + shaping files + optional TSA
    /// daemon URL. When enabled, shaping owns per-path config.
    pub shaping_enabled: bool,
    pub shaping_files: Vec<String>,
    pub shaping_tsa_url: String,
}

impl ThroughputConfig {
    /// Validate throughput settings at the config boundary (spec 004 US2).
    ///
    /// # Errors
    /// Returns a message when shaping is enabled without any shaping files.
    pub fn validate(&self) -> Result<(), String> {
        if self.shaping_enabled && self.shaping_files.iter().all(|f| f.trim().is_empty()) {
            return Err(
                "throughput.shaping_files must list at least one file when shaping_enabled".into(),
            );
        }
        Ok(())
    }

    /// Resolve traffic-shaping settings into the renderer type.
    #[must_use]
    pub fn to_shaping(&self) -> iris_core::ShapingSettings {
        iris_core::ShapingSettings {
            enabled: self.shaping_enabled,
            files: self.shaping_files.clone(),
            tsa_url: self.shaping_tsa_url.clone(),
        }
    }

    /// Resolve the egress-path timeouts/limits into the renderer type.
    #[must_use]
    pub fn to_path_tuning(&self) -> iris_core::EgressPathTuning {
        iris_core::EgressPathTuning {
            max_connections_per_source: self.max_connections_per_source,
            connect_timeout: self.connect_timeout.clone(),
            greeting_timeout: self.greeting_timeout.clone(),
            mail_from_timeout: self.mail_from_timeout.clone(),
            rcpt_to_timeout: self.rcpt_to_timeout.clone(),
            data_timeout: self.data_timeout.clone(),
            idle_timeout: self.idle_timeout.clone(),
        }
    }
}

/// VERP (return-path) configuration (spec 004 US1). Disabled by default; an
/// unconfigured deployment renders no VERP policy. The HMAC key that
/// authenticates per-message bounce addresses is NOT configured here: kumod
/// reads it at policy runtime from the operator-set `IRIS_VERP_SECRET`
/// environment variable, so the control plane never holds or renders it
/// (FR-008).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct VerpConfig {
    pub enabled: bool,
    pub default_bounce_domain: String,
    pub domain_map: Vec<VerpDomainMap>,
    pub hmac_len: u8,
}

impl Default for VerpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            default_bounce_domain: String::new(),
            domain_map: Vec::new(),
            hmac_len: 16,
        }
    }
}

/// A per-From-domain → bounce-domain override.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct VerpDomainMap {
    pub from_domain: String,
    pub bounce_domain: String,
}

impl VerpConfig {
    /// Validate VERP settings at the config boundary (spec 004 FR-053). A
    /// disabled config always validates.
    ///
    /// # Errors
    /// Returns a message describing the first invalid field.
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if self.default_bounce_domain.trim().is_empty() {
            return Err("verp.default_bounce_domain is required when verp.enabled".into());
        }
        if !(8..=64).contains(&self.hmac_len) {
            return Err(format!(
                "verp.hmac_len must be between 8 and 64 (got {})",
                self.hmac_len
            ));
        }
        for m in &self.domain_map {
            if m.from_domain.trim().is_empty() || m.bounce_domain.trim().is_empty() {
                return Err("verp.domain_map entries need from_domain and bounce_domain".into());
            }
        }
        Ok(())
    }

    /// Resolve to the renderer's [`iris_core::VerpSettings`]. Lowercases domains
    /// for stable matching against the From header.
    #[must_use]
    pub fn to_resolved(&self) -> iris_core::VerpSettings {
        iris_core::VerpSettings {
            enabled: self.enabled,
            default_bounce_domain: self.default_bounce_domain.to_lowercase(),
            domain_map: self
                .domain_map
                .iter()
                .map(|m| iris_core::BounceDomainMapping {
                    from_domain: m.from_domain.to_lowercase(),
                    bounce_domain: m.bounce_domain.to_lowercase(),
                })
                .collect(),
            accepted_domains: Vec::new(),
            hmac_len: self.hmac_len,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub http: HttpConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct HttpConfig {
    pub addr: String,
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DataConfig {
    pub database: DatabaseConfig,
    pub redis: RedisConfig,
}

#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    pub dsn: String,
    pub max_conns: u32,
    pub min_conns: u32,
    #[serde(with = "humantime_serde")]
    pub conn_max_lifetime: Duration,
    pub migrate_on_start: bool,
}

#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct RedisConfig {
    pub addr: String,
    pub password: String,
    pub db: i64,
    /// This node's name in the stream consumer group. Empty: the node id in
    /// cluster mode, else `iris-1`.
    pub consumer_name: String,
    /// When true, treat `addr` as a comma-separated list of seed `host:port`
    /// nodes and connect in Redis/Valkey Cluster mode. Defaults to false
    /// (single-node), which is the standard deployment.
    pub cluster: bool,
}

#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    #[serde(with = "humantime_serde")]
    pub session_ttl: Duration,
    pub session_token_secret: String,
    /// Hex-encoded 32-byte AES-256-GCM key for secret-at-rest encryption.
    pub secret_key: String,
    pub mfa_required: bool,
    pub dev_bypass: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct KumoConfig {
    pub base_url: String,
    pub stub: bool,
    pub config_path: String,
    pub reload_command: String,
    pub reload_url: String,
    pub restart_command: String,
    pub restart_url: String,
    pub log_stream_redis_url: String,
    /// Optional base URL of the `kumo-proxy` egress proxy daemon. When set,
    /// `iris doctor` probes its reachability; empty ⇒ not integrated/managed.
    pub proxy_url: String,
    /// Optional base URL of the KumoMTA traffic-shaping-automation (`tsa-daemon`).
    /// When set, `iris doctor` probes its reachability; empty ⇒ not integrated.
    pub tsa_url: String,
    /// HTTP endpoint the generated kumod policy ships log records to (the log
    /// hook). Empty disables the hook. Logs reach iris's ingest pipeline here.
    pub log_hook_url: String,
    /// Mail-event log transport (spec 004 US3): `"http"` (default) uses the HTTP
    /// log hook above; `"redis_stream"` makes the policy XADD records straight to
    /// the shared stream (reusing the iris redis seed), lower-overhead for mass
    /// mailing. Any other value is treated as `"http"`.
    pub log_transport: String,
    /// Stream name for `log_transport = "redis_stream"` (the `log-stream` worker
    /// consumes `iris.mail.events`).
    pub log_stream_name: String,
    /// Where each node materializes the per-route webhook signing secrets as a
    /// `0600` env file (spec 004 US4, FR-032), which kumod reads via
    /// `EnvironmentFile=` to populate `IRIS_WEBHOOK_SECRET_<n>`. Empty disables
    /// materialization (no signed webhook routes, or the operator wires it another
    /// way). The VERP key is NOT written here — it is operator-set env (FR-008).
    pub webhook_secret_env_path: String,
    /// Where each node materializes the SMTP-AUTH credential passwords as a `0600`
    /// env file (FR-006), which kumod reads to populate `IRIS_SMTP_PW_<index>` for
    /// the generated `smtp_server_auth_plain` handler. Empty disables materialization
    /// (no require-auth listener, or the operator wires it another way).
    pub smtp_auth_env_path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RspamdConfig {
    pub base_url: String,
    pub stub: bool,
    pub mode: String,
    /// Spec 004 US5: stamp `X-Spam*`/`X-Rspamd-Action` headers on scanned mail.
    pub add_headers: bool,
    /// Spec 004 US5: Redis stream for per-scan result rows (empty = off).
    pub result_stream: String,
}

impl RspamdConfig {
    /// Resolve the scan-enrichment settings for the renderer.
    #[must_use]
    pub fn to_scan_enrichment(&self) -> iris_core::ScanEnrichment {
        iris_core::ScanEnrichment {
            add_headers: self.add_headers,
            result_stream: self.result_stream.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LogConfig {
    pub level: String,
}

/// Cluster HA settings (spec `002-cluster-ha`). Disabled by default — a plain
/// single-node deployment sets none of these and runs exactly as before (the
/// permanent-leader shim in `iris-cluster`, research D8).
#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct ClusterConfig {
    /// Opt into clustering. Default false (single-node).
    pub enabled: bool,
    /// This node's stable identity within the cluster.
    pub node_id: String,
    /// Peer nodes as `node_id@host:port` entries.
    pub peers: Vec<String>,
    /// Internal bind address for node-to-node (Raft) RPC.
    pub bind: String,
    /// Shared cluster secret / inter-node auth material. From env or a secret
    /// manager — never source. Required when `enabled` (research D7).
    pub secret: String,
    /// Directory for the per-node embedded Raft store (log + snapshots, research
    /// D1). Empty ⇒ a sensible per-node default derived from `node_id` at
    /// startup (`./data/cluster/<node_id>`). Never holds secrets or event data.
    pub data_dir: String,
    /// Permit plaintext (`http://`, or bare `host:port`) peer URLs for the
    /// node-to-node Raft RPC. Default `false`: when clustering is `enabled`, every
    /// peer address (and this node's `bind`) must be `https://`, so a deployment
    /// that fronts the RPC port with TLS (service mesh / sidecar / LB) cannot
    /// silently fall back to sending consensus traffic in the clear (security
    /// review HIGH-1 transport confidentiality). Set `true` only for a trusted
    /// network or local testing.
    pub allow_insecure: bool,
    /// This node's self-declared identity (spec 003 US2, FR-011): the node-scoped
    /// facts the leader records and every node renders against — listener binds,
    /// EHLO hostname, spool paths, the egress IPs this node owns, and its proxy
    /// endpoint. Empty in single-node mode.
    pub identity: NodeIdentityConfig,
}

/// Self-declared node identity (spec 003 US2). Plain config data; `bin/iris`
/// converts it to an `iris_core::NodeRegistration` at startup.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NodeIdentityConfig {
    /// EHLO / banner hostname this node presents.
    pub hostname: String,
    /// KumoMTA spool data + metadata directories (node-local).
    pub spool_data_path: String,
    pub spool_meta_path: String,
    /// Egress IPs this node physically owns (binds directly); every other node
    /// reaches them via this node's `proxy_endpoint`. A self-declared fact —
    /// NOT which pool an IP serves (that is operator intent, kept separate).
    pub owned_egress_ips: Vec<String>,
    /// This node's SOCKS5 proxy `host:port` that peers hop for its owned IPs.
    /// Empty ⇒ this node advertises no proxy (peers cannot egress via its IPs).
    pub proxy_endpoint: String,
    /// Node-scoped listeners (FR-013): binds moved out of the shared snapshot so
    /// each node binds its own addresses.
    pub listeners: Vec<NodeListenerConfig>,
}

/// A node-scoped listener spec (spec 003 US2, FR-013). Mirrors the renderable
/// listener fields; `bin/iris` assigns a stable id at startup.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NodeListenerConfig {
    pub name: String,
    /// `inbound-mx` | `submission`.
    pub kind: String,
    pub bind: String,
    pub port: u16,
    /// EHLO/MX hostname this listener announces.
    pub hostname: String,
    pub relay_allowlist: Vec<String>,
    /// Offer STARTTLS using the cert/key below.
    pub tls_enabled: bool,
    pub tls_cert_path: String,
    pub tls_key_path: String,
    /// Require SMTP AUTH (submission).
    pub require_auth: bool,
    /// Max accepted message size in bytes; 0 means no explicit cap.
    pub max_message_size: i64,
    /// Spec 007: authorized header `From:` domains (submission listeners).
    pub allowed_from_domains: Vec<String>,
    pub enabled: bool,
}

impl std::fmt::Debug for AuthConfig {
    /// Redacts `session_token_secret` and `secret_key` so neither can reach a log
    /// line or panic message via this struct or the derived `Debug` of the
    /// top-level [`Config`] (security review residual — same treatment as
    /// [`ClusterConfig`]).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthConfig")
            .field("session_ttl", &self.session_ttl)
            .field("session_token_secret", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .field("mfa_required", &self.mfa_required)
            .field("dev_bypass", &self.dev_bypass)
            .finish()
    }
}

impl std::fmt::Debug for RedisConfig {
    /// Redacts `password` (security review residual).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisConfig")
            .field("addr", &self.addr)
            .field("password", &"<redacted>")
            .field("db", &self.db)
            .field("consumer_name", &self.consumer_name)
            .field("cluster", &self.cluster)
            .finish()
    }
}

impl std::fmt::Debug for DatabaseConfig {
    /// Redacts `dsn`, which routinely embeds a password
    /// (`postgres://user:pass@host`), from this struct and the derived `Debug`
    /// of the top-level [`Config`] (security review residual).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("dsn", &"<redacted>")
            .field("max_conns", &self.max_conns)
            .field("min_conns", &self.min_conns)
            .field("conn_max_lifetime", &self.conn_max_lifetime)
            .field("migrate_on_start", &self.migrate_on_start)
            .finish()
    }
}

impl std::fmt::Debug for ClusterConfig {
    /// Redacts `secret` so it can never reach a log line or panic message
    /// (security review MEDIUM-2).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClusterConfig")
            .field("enabled", &self.enabled)
            .field("node_id", &self.node_id)
            .field("peers", &self.peers)
            .field("bind", &self.bind)
            .field("secret", &"<redacted>")
            .field("data_dir", &self.data_dir)
            .field("allow_insecure", &self.allow_insecure)
            .finish()
    }
}

impl ClusterConfig {
    /// The per-node embedded Raft store directory: the configured `data_dir` if
    /// set, otherwise `./data/cluster/<node_id>`. Never stores secrets or events.
    #[must_use]
    pub fn resolved_data_dir(&self) -> std::path::PathBuf {
        if self.data_dir.trim().is_empty() {
            let node = if self.node_id.trim().is_empty() {
                "iris-1"
            } else {
                self.node_id.trim()
            };
            std::path::PathBuf::from("data").join("cluster").join(node)
        } else {
            std::path::PathBuf::from(self.data_dir.trim())
        }
    }
}

// ---- Defaults (used when the file or a field is absent) --------------------

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            addr: ":8080".into(),
            timeout: Duration::from_secs(30),
        }
    }
}
impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            dsn: "postgres://iris:iris@localhost:5432/iris?sslmode=disable".into(),
            max_conns: 10,
            min_conns: 2,
            conn_max_lifetime: Duration::from_secs(3600),
            migrate_on_start: true,
        }
    }
}
impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            addr: "localhost:6379".into(),
            password: String::new(),
            db: 0,
            consumer_name: String::new(),
            cluster: false,
        }
    }
}
impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            session_ttl: Duration::from_secs(12 * 3600),
            session_token_secret: String::new(),
            secret_key: String::new(),
            mfa_required: true,
            dev_bypass: false,
        }
    }
}
impl Default for KumoConfig {
    fn default() -> Self {
        Self {
            base_url: "http://localhost:8000".into(),
            stub: true,
            config_path: "/opt/kumomta/etc/policy/iris_generated.lua".into(),
            reload_command: String::new(),
            reload_url: String::new(),
            restart_command: String::new(),
            restart_url: String::new(),
            log_stream_redis_url: String::new(),
            proxy_url: String::new(),
            tsa_url: String::new(),
            log_hook_url: String::new(),
            log_transport: "http".into(),
            log_stream_name: "iris.mail.events".into(),
            webhook_secret_env_path: String::new(),
            smtp_auth_env_path: String::new(),
        }
    }
}
impl KumoConfig {
    /// Resolve the configured log transport (spec 004 US3). Anything other than
    /// `"redis_stream"` (case-insensitive) is the default HTTP hook.
    #[must_use]
    pub fn resolve_log_transport(&self) -> iris_core::LogTransport {
        if self
            .log_transport
            .trim()
            .eq_ignore_ascii_case("redis_stream")
        {
            let stream = if self.log_stream_name.trim().is_empty() {
                "iris.mail.events".to_string()
            } else {
                self.log_stream_name.clone()
            };
            iris_core::LogTransport::RedisStream { stream }
        } else {
            iris_core::LogTransport::Http
        }
    }
}
impl Default for RspamdConfig {
    fn default() -> Self {
        Self {
            base_url: "http://localhost:11334".into(),
            stub: true,
            mode: String::new(),
            add_headers: false,
            result_stream: String::new(),
        }
    }
}
impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
        }
    }
}
impl Default for ClusterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            node_id: "iris-1".into(),
            peers: Vec::new(),
            bind: String::new(),
            secret: String::new(),
            data_dir: String::new(),
            allow_insecure: false,
            identity: NodeIdentityConfig::default(),
        }
    }
}

impl Config {
    /// Load from an optional YAML path (defaults if `None` or missing), then apply
    /// environment overrides, then validate.
    ///
    /// # Errors
    /// Returns a validation error for unreadable/invalid YAML or failed validation.
    pub fn load(path: Option<&str>) -> Result<Self, DomainError> {
        let mut cfg = match path {
            Some(p) if std::path::Path::new(p).exists() => {
                let raw = std::fs::read_to_string(p)
                    .map_err(|e| DomainError::validation(format!("read config {p}: {e}")))?;
                serde_yaml::from_str(&raw)
                    .map_err(|e| DomainError::validation(format!("parse config {p}: {e}")))?
            }
            _ => Config::default(),
        };
        cfg.apply_env_overrides();
        cfg.validate()?;
        Ok(cfg)
    }

    /// Apply `IRIS_*` environment overrides for secrets and connections.
    pub fn apply_env_overrides(&mut self) {
        use std::env::var;
        if let Ok(v) = var("IRIS_DATABASE_DSN") {
            self.data.database.dsn = v;
        }
        if let Ok(v) = var("IRIS_REDIS_ADDR") {
            self.data.redis.addr = v;
        }
        if let Ok(v) = var("IRIS_REDIS_PASSWORD") {
            self.data.redis.password = v;
        }
        if let Ok(v) = var("IRIS_REDIS_CLUSTER") {
            self.data.redis.cluster =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_HTTP_ADDR") {
            self.server.http.addr = v;
        }
        if let Ok(v) = var("IRIS_SESSION_SECRET") {
            self.auth.session_token_secret = v;
        }
        if let Ok(v) = var("IRIS_SECRET_KEY") {
            self.auth.secret_key = v;
        }
        if let Ok(v) = var("IRIS_AUTH_DEV_BYPASS") {
            self.auth.dev_bypass =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_LOG_LEVEL") {
            self.log.level = v;
        }
        if let Ok(v) = var("IRIS_CLUSTER_ENABLED") {
            self.cluster.enabled =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_CLUSTER_NODE_ID") {
            self.cluster.node_id = v;
        }
        if let Ok(v) = var("IRIS_CLUSTER_PEERS") {
            self.cluster.peers = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
        }
        if let Ok(v) = var("IRIS_CLUSTER_BIND") {
            self.cluster.bind = v;
        }
        if let Ok(v) = var("IRIS_CLUSTER_SECRET") {
            self.cluster.secret = v;
        }
        if let Ok(v) = var("IRIS_CLUSTER_DATA_DIR") {
            self.cluster.data_dir = v;
        }
        if let Ok(v) = var("IRIS_CLUSTER_ALLOW_INSECURE") {
            self.cluster.allow_insecure =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        // Node-identity overrides (003 US2, FR-011): let a deployment template set
        // per-node facts from the environment without a bespoke config file.
        if let Ok(v) = var("IRIS_NODE_HOSTNAME") {
            self.cluster.identity.hostname = v;
        }
        if let Ok(v) = var("IRIS_NODE_PROXY_ENDPOINT") {
            self.cluster.identity.proxy_endpoint = v;
        }
        if let Ok(v) = var("IRIS_NODE_OWNED_EGRESS_IPS") {
            self.cluster.identity.owned_egress_ips = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
        }
        // KumoMTA adapter: `IRIS_KUMOMTA_STUB=false` switches iris from the
        // in-memory stub to the live `kumod` driver; the config path and
        // reload/restart hooks tell that driver where to write and how to
        // reload/restart (used by the mail-routing e2e harness and real deploys).
        if let Ok(v) = var("IRIS_KUMOMTA_STUB") {
            self.kumomta.stub =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_KUMOMTA_CONFIG_PATH") {
            self.kumomta.config_path = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_RELOAD_COMMAND") {
            self.kumomta.reload_command = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_RELOAD_URL") {
            self.kumomta.reload_url = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_RESTART_COMMAND") {
            self.kumomta.restart_command = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_RESTART_URL") {
            self.kumomta.restart_url = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_BASE_URL") {
            self.kumomta.base_url = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_LOG_HOOK_URL") {
            self.kumomta.log_hook_url = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_LOG_TRANSPORT") {
            self.kumomta.log_transport = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_LOG_STREAM_NAME") {
            self.kumomta.log_stream_name = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_WEBHOOK_SECRET_ENV_PATH") {
            self.kumomta.webhook_secret_env_path = v;
        }
        if let Ok(v) = var("IRIS_KUMOMTA_SMTP_AUTH_ENV_PATH") {
            self.kumomta.smtp_auth_env_path = v;
        }
        // rspamd: base URL and enforce/report mode for the filtering integration.
        if let Ok(v) = var("IRIS_RSPAMD_BASE_URL") {
            self.rspamd.base_url = v;
        }
        if let Ok(v) = var("IRIS_RSPAMD_STUB") {
            self.rspamd.stub =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_RSPAMD_MODE") {
            self.rspamd.mode = v;
        }
        if let Ok(v) = var("IRIS_RSPAMD_ADD_HEADERS") {
            self.rspamd.add_headers =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_RSPAMD_RESULT_STREAM") {
            self.rspamd.result_stream = v;
        }
        // VERP (spec 004 US1): enable + bounce domain + HMAC length. The HMAC key
        // itself (`IRIS_VERP_SECRET`) is NOT config: it is read straight from the
        // environment at the point of use (policy render in kumod; bounce
        // verification in the dsn worker) and never stored on the config (FR-008).
        if let Ok(v) = var("IRIS_VERP_ENABLED") {
            self.verp.enabled =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Ok(v) = var("IRIS_VERP_DEFAULT_BOUNCE_DOMAIN") {
            self.verp.default_bounce_domain = v;
        }
        if let Ok(v) = var("IRIS_VERP_HMAC_LEN") {
            if let Ok(n) = v.trim().parse::<u8>() {
                self.verp.hmac_len = n;
            }
        }
    }

    /// Fail-fast validation of required secrets/invariants (spec FR-048, FR-005).
    ///
    /// # Errors
    /// Returns a validation error when a required secret is missing.
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.auth.session_token_secret.trim().is_empty() && !self.auth.dev_bypass {
            return Err(DomainError::validation(
                "auth.session_token_secret (or IRIS_SESSION_SECRET) is required unless auth.dev_bypass is true",
            ));
        }
        if self.auth.secret_key.trim().is_empty() && !self.auth.dev_bypass {
            return Err(DomainError::validation(
                "auth.secret_key (or IRIS_SECRET_KEY, hex 32 bytes) is required unless auth.dev_bypass is true",
            ));
        }
        if self.data.database.min_conns > self.data.database.max_conns {
            return Err(DomainError::validation(
                "data.database.min_conns exceeds max_conns",
            ));
        }
        self.verp.validate().map_err(DomainError::validation)?;
        self.throughput
            .validate()
            .map_err(DomainError::validation)?;
        if self.cluster.enabled {
            if self.cluster.node_id.trim().is_empty() {
                return Err(DomainError::validation(
                    "cluster.node_id (or IRIS_CLUSTER_NODE_ID) is required when cluster.enabled",
                ));
            }
            if self.cluster.peers.is_empty() {
                return Err(DomainError::validation(
                    "cluster.peers (or IRIS_CLUSTER_PEERS) must list at least one peer when cluster.enabled",
                ));
            }
            if self.cluster.bind.trim().is_empty() {
                return Err(DomainError::validation(
                    "cluster.bind (or IRIS_CLUSTER_BIND) is required when cluster.enabled; set it to a private interface",
                ));
            }
            // A short secret is weak key material for the inter-node HMAC
            // (security review MEDIUM-1). dev_bypass still allows a weak/empty
            // value for local testing, but Signer::new rejects empty outright.
            if !self.auth.dev_bypass && self.cluster.secret.trim().len() < 32 {
                return Err(DomainError::validation(
                    "cluster.secret (or IRIS_CLUSTER_SECRET) must be at least 32 characters when cluster.enabled",
                ));
            }
            // Require encrypted peer transport unless explicitly opted out. Peer
            // URLs carry the node-to-node Raft/consensus traffic; a plaintext
            // (`http://` or bare `host:port`) URL would send it in the clear
            // (security review HIGH-1). TLS is terminated by the deployment
            // (mesh/sidecar/LB); here we only enforce that every configured peer
            // URL names `https`.
            if !self.cluster.allow_insecure {
                for peer in &self.cluster.peers {
                    let addr = peer.split_once('@').map_or(peer.trim(), |(_, a)| a.trim());
                    if !addr.to_ascii_lowercase().starts_with("https://") {
                        return Err(DomainError::validation(format!(
                            "cluster peer '{peer}' must use an https:// URL when cluster.enabled; \
                             set cluster.allow_insecure (or IRIS_CLUSTER_ALLOW_INSECURE) to true \
                             only for a trusted network or local testing"
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}
