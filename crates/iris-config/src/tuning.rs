//! Return-path (VERP) and throughput settings (spec 004).

use serde::Deserialize;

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
            key_path: String::new(),
        }
    }
}
