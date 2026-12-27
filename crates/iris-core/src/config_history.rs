//! Configuration versions (spec 011): what is applied is kept, can be compared, and
//! can be written back into the catalog.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::entity::{Listener, RoutingRule, Vmta, VmtaGroup};
use crate::error::{DomainError, DomainResult, ErrorKind};
use crate::model::{Page, Pagination};
use crate::repo::ConfigStateRepository;
use crate::snapshot::{ConfigSnapshot, InboundRouteEntry, TlsPolicyEntry};

/// Versions that are kept, besides the active one.
pub const KEPT_VERSIONS: i64 = 200;
pub const MAX_NOTE_CHARS: usize = 500;

/// Identifies exactly what would be applied on every node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Revision(pub String);

/// The number of a version, shown as `v128`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VersionId(pub i64);

impl std::fmt::Display for VersionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "v{}", self.0)
    }
}

/// The configuration is not the one that was reviewed.
#[must_use]
pub fn revision_changed(current: &str) -> DomainError {
    DomainError::new(
        ErrorKind::Conflict,
        "REVISION_CHANGED",
        "the configuration changed since you reviewed it; nothing was done",
    )
    .with_details(serde_json::json!({ "current_revision": current }))
}

/// Everything the policy is generated from, read at one moment. Unlike a
/// [`ConfigSnapshot`] it also has the disabled entries and what a restore needs to know.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ConfigCatalog {
    pub listeners: Vec<Listener>,
    pub vmtas: Vec<Vmta>,
    pub vmta_groups: Vec<VmtaGroup>,
    pub routing_rules: Vec<RoutingRule>,
    pub dkim: Vec<CatalogDkim>,
    pub tls_policies: Vec<TlsPolicyEntry>,
    pub inbound_routes: Vec<CatalogInbound>,
    pub credentials: Vec<CatalogCredential>,
    pub bounce_domain: String,
    /// Registered cluster nodes. Empty without a cluster.
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogDkim {
    pub domain: String,
    pub selector: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogInbound {
    pub route: InboundRouteEntry,
    pub enabled: bool,
    pub has_secret: bool,
}

/// An SMTP AUTH user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogCredential {
    pub username: String,
    pub enabled: bool,
}

/// What a restore writes into the catalog. Entries have their final content.
#[derive(Debug, Clone, Default)]
pub struct RestoreChange {
    pub listeners: Vec<Listener>,
    pub vmtas: Vec<Vmta>,
    pub vmta_groups: Vec<VmtaGroup>,
    pub routing_rules: Vec<RoutingRule>,
    /// Domain, and whether it signs.
    pub dkim: Vec<(String, bool)>,
    pub tls_policies: Vec<TlsPolicyEntry>,
    pub removed_tls_policies: Vec<String>,
    /// The route, and whether it is enabled.
    pub inbound_routes: Vec<(InboundRouteEntry, bool)>,
}

/// Decides on a restore. Called while nobody else can change the catalog.
pub trait RestoreDecision: Send + Sync {
    /// # Errors
    /// If the restore is refused.
    fn decide(&self, catalog: &ConfigCatalog) -> DomainResult<RestoreChange>;
    /// # Errors
    /// If the restored catalog cannot be rendered.
    fn revision(&self, restored: &ConfigCatalog) -> DomainResult<Revision>;
}

/// Reads and restores the catalog as a whole.
#[async_trait]
pub trait ConfigCatalogRepository: Send + Sync {
    /// The catalog at one moment, never half of a concurrent change.
    async fn read(&self) -> DomainResult<ConfigCatalog>;
    /// Writes what `decision` says, all of it or nothing, and remembers the source.
    async fn restore(
        &self,
        from: VersionId,
        restored_by: &str,
        decision: &dyn RestoreDecision,
    ) -> DomainResult<Revision>;
}

/// An applied configuration to save.
#[derive(Debug, Clone)]
pub struct AppliedVersion {
    /// Written to `config_state`, where cluster nodes read it.
    pub content: String,
    pub checksum: String,
    pub init_checksum: String,
    /// The snapshot that nodes render from, with the leader's epoch. `None` without a cluster.
    pub published: Option<(String, i64)>,
    pub policy_format: i32,
    pub author: String,
    pub note: Option<String>,
    pub revision: Revision,
    /// Snapshot and policy for the history, without credentials.
    pub stored_snapshot: Value,
    pub stored_content: String,
    /// Changed entries by type, see [`ConfigVersion::summary`].
    pub summary: Value,
}

/// The version that is active after saving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedVersion {
    pub version: VersionId,
    /// False if the same configuration was active already.
    pub created: bool,
}

/// A version without its content.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigVersionInfo {
    pub version: VersionId,
    pub created_at: DateTime<Utc>,
    pub author: String,
    pub note: Option<String>,
    /// By entry type: how many were `added`, `changed` and `removed`. Empty for the first.
    pub summary: Value,
    pub restored_from: Option<VersionId>,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct ConfigVersion {
    pub info: ConfigVersionInfo,
    pub revision: Revision,
    pub content: String,
    pub policy_format: i32,
    pub epoch: i64,
    /// As stored; can be from an older or newer release.
    pub snapshot: Value,
}

/// Held while a configuration is applied or restored.
pub type ApplyLock = Box<dyn std::any::Any + Send>;

/// The active configuration and its history.
#[async_trait]
pub trait ConfigHistoryRepository: ConfigStateRepository {
    /// Waits until no other apply or restore runs, on any node.
    async fn lock(&self) -> DomainResult<ApplyLock>;
    /// Makes a configuration the active one and adds a version if it differs from the
    /// active one, both or neither.
    async fn save(&self, applied: &AppliedVersion) -> DomainResult<SavedVersion>;
    async fn versions(&self, page: Pagination) -> DomainResult<Page<ConfigVersionInfo>>;
    /// `NotFound` if it never existed or was pruned.
    async fn version(&self, id: VersionId) -> DomainResult<ConfigVersion>;
    async fn active_version(&self) -> DomainResult<Option<ConfigVersion>>;
}

/// `text` without the credentials in its URLs: user info and query strings.
#[must_use]
pub fn mask_credentials(text: &str) -> String {
    const END: [char; 2] = ['\'', '"'];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (before, url) = rest.split_at(start + 3);
        out.push_str(before);
        let end = url
            .find(|c: char| c.is_whitespace() || END.contains(&c))
            .unwrap_or(url.len());
        let (url, after) = url.split_at(end);
        let authority_end = url.find(['/', '?', '#']).unwrap_or(url.len());
        let url = match url[..authority_end].rfind('@') {
            Some(at) => format!("***{}", &url[at..]),
            None => url.to_string(),
        };
        match url.split_once('?') {
            Some((path, query)) if !query.is_empty() => {
                out.push_str(path);
                out.push_str("?***");
            }
            _ => out.push_str(&url),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// `snapshot` as it is kept in the history: without the credentials in the URLs of
/// global settings and webhooks.
///
/// # Errors
/// If it cannot be serialized.
pub fn stored_snapshot(snapshot: &ConfigSnapshot) -> DomainResult<Value> {
    let mut value = serde_json::to_value(snapshot)
        .map_err(|e| DomainError::internal(format!("serialize snapshot: {e}")))?;
    for part in ["global", "inbound_routes"] {
        if let Some(part) = value.get_mut(part) {
            mask_strings(part);
        }
    }
    Ok(value)
}

/// Whether [`mask_credentials`] left something out of `url`.
#[must_use]
pub fn is_masked(url: &str) -> bool {
    url.contains("://***@") || url.ends_with("?***")
}

/// Masks every string in `value`.
pub fn mask_strings(value: &mut Value) {
    match value {
        Value::String(s) => *s = mask_credentials(s),
        Value::Array(items) => items.iter_mut().for_each(mask_strings),
        Value::Object(fields) => fields.values_mut().for_each(mask_strings),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_in_urls_are_masked() {
        for (text, masked) in [
            (
                "node = 'redis://:p@ss@h:6379/0' }",
                "node = 'redis://***@h:6379/0' }",
            ),
            ("https://u:p@h/x?token=s\nb", "https://***@h/x?***\nb"),
            (
                "\"http://h/a@b\" http://h?k=v",
                "\"http://h/a@b\" http://h?***",
            ),
            ("http://h/x? a@b.c ://", "http://h/x? a@b.c ://"),
            ("no url: x@y", "no url: x@y"),
        ] {
            assert_eq!(mask_credentials(text), masked);
            assert_eq!(mask_credentials(masked), masked, "again");
        }
    }

    #[test]
    fn a_stored_snapshot_has_no_credentials() {
        let mut snapshot = ConfigSnapshot::default();
        snapshot.global.suppression_redis_url = "redis://:secret@h".into();
        snapshot.global.shaping.tsa_url = "http://u:secret@tsa".into();
        snapshot.inbound_routes.push(InboundRouteEntry {
            destination: "https://hook/?key=secret".into(),
            ..Default::default()
        });
        let stored = stored_snapshot(&snapshot).unwrap();
        assert!(!stored.to_string().contains("secret"));
        let destination = stored["inbound_routes"][0]["destination"].as_str().unwrap();
        assert_eq!(destination, "https://hook/?***");
        assert!(is_masked(destination) && is_masked("redis://***@h"));
        assert!(!is_masked("https://hook/x") && !is_masked("/mail"));
    }
}
