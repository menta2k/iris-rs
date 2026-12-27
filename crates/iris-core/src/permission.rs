//! The single canonical permission vocabulary (spec FR-007). Both the server-side
//! RBAC middleware and the frontend nav-visibility derive from this enum — there is
//! no second, coarser vocabulary.

use std::collections::HashSet;

use crate::error::DomainError;

/// A fine-grained capability checked before a protected operation.
///
/// The wildcard [`Permission::All`] (`*`) satisfies every check and is reserved
/// for the `owner` role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    VmtaRead,
    VmtaWrite,
    RoutingRead,
    RoutingWrite,
    MailRead,
    QueueRead,
    QueueControl,
    ServiceControl,
    WorkerLogsRead,
    DkimRead,
    DkimWrite,
    SuppressionRead,
    SuppressionWrite,
    /// Gates inbound routes (name retained from the original for compatibility).
    WebhookRead,
    WebhookWrite,
    RspamdRead,
    UserRead,
    UserWrite,
    AuditRead,
    DashboardRead,
    SettingsRead,
    SettingsWrite,
    InjectionRead,
    InjectionWrite,
    MonitoringRead,
    MonitoringWrite,
    /// Read cluster health (leader, quorum, event-backlog). Spec 002-cluster-ha.
    ClusterRead,
    /// Register node identity / write cluster coordination state. Spec 003.
    ClusterWrite,
    /// Read access to operator diagnostic tools (Tools → Self Test). Spec 006.
    ToolsRead,
    /// See alert rules and incidents. Spec 015.
    AlertsRead,
    /// Change rules, acknowledge and silence.
    AlertsWrite,
    /// Wildcard: grants everything. Reserved for `owner`.
    All,
}

impl Permission {
    /// The canonical wire string (matches the original iris permission strings).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Permission::VmtaRead => "vmta:read",
            Permission::VmtaWrite => "vmta:write",
            Permission::RoutingRead => "routing:read",
            Permission::RoutingWrite => "routing:write",
            Permission::MailRead => "mail:read",
            Permission::QueueRead => "queue:read",
            Permission::QueueControl => "queue:control",
            Permission::ServiceControl => "service:control",
            Permission::WorkerLogsRead => "worker-logs:read",
            Permission::DkimRead => "dkim:read",
            Permission::DkimWrite => "dkim:write",
            Permission::SuppressionRead => "suppression:read",
            Permission::SuppressionWrite => "suppression:write",
            Permission::WebhookRead => "webhook:read",
            Permission::WebhookWrite => "webhook:write",
            Permission::RspamdRead => "rspamd:read",
            Permission::UserRead => "user:read",
            Permission::UserWrite => "user:write",
            Permission::AuditRead => "audit:read",
            Permission::DashboardRead => "dashboard:read",
            Permission::SettingsRead => "settings:read",
            Permission::SettingsWrite => "settings:write",
            Permission::InjectionRead => "injection:read",
            Permission::InjectionWrite => "injection:write",
            Permission::MonitoringRead => "monitoring:read",
            Permission::MonitoringWrite => "monitoring:write",
            Permission::ClusterRead => "cluster:read",
            Permission::ClusterWrite => "cluster:write",
            Permission::ToolsRead => "tools:read",
            Permission::AlertsRead => "alerts:read",
            Permission::AlertsWrite => "alerts:write",
            Permission::All => "*",
        }
    }

    /// Parse a wire string into a [`Permission`].
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "vmta:read" => Permission::VmtaRead,
            "vmta:write" => Permission::VmtaWrite,
            "routing:read" => Permission::RoutingRead,
            "routing:write" => Permission::RoutingWrite,
            "mail:read" => Permission::MailRead,
            "queue:read" => Permission::QueueRead,
            "queue:control" => Permission::QueueControl,
            "service:control" => Permission::ServiceControl,
            "worker-logs:read" => Permission::WorkerLogsRead,
            "dkim:read" => Permission::DkimRead,
            "dkim:write" => Permission::DkimWrite,
            "suppression:read" => Permission::SuppressionRead,
            "suppression:write" => Permission::SuppressionWrite,
            "webhook:read" => Permission::WebhookRead,
            "webhook:write" => Permission::WebhookWrite,
            "rspamd:read" => Permission::RspamdRead,
            "user:read" => Permission::UserRead,
            "user:write" => Permission::UserWrite,
            "audit:read" => Permission::AuditRead,
            "dashboard:read" => Permission::DashboardRead,
            "settings:read" => Permission::SettingsRead,
            "settings:write" => Permission::SettingsWrite,
            "injection:read" => Permission::InjectionRead,
            "injection:write" => Permission::InjectionWrite,
            "monitoring:read" => Permission::MonitoringRead,
            "monitoring:write" => Permission::MonitoringWrite,
            "cluster:read" => Permission::ClusterRead,
            "cluster:write" => Permission::ClusterWrite,
            "tools:read" => Permission::ToolsRead,
            "alerts:read" => Permission::AlertsRead,
            "alerts:write" => Permission::AlertsWrite,
            "*" => Permission::All,
            _ => return None,
        })
    }
}

/// An efficient lookup set of granted permissions.
#[derive(Debug, Clone, Default)]
pub struct PermissionSet {
    inner: HashSet<Permission>,
}

impl PermissionSet {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build from wire strings, ignoring any unrecognized entries.
    #[must_use]
    pub fn from_strings<I, S>(perms: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let inner = perms
            .into_iter()
            .filter_map(|p| Permission::parse(p.as_ref()))
            .collect();
        Self { inner }
    }

    pub fn insert(&mut self, p: Permission) {
        self.inner.insert(p);
    }

    /// Whether the set grants `required`, honoring the wildcard.
    #[must_use]
    pub fn has(&self, required: Permission) -> bool {
        self.inner.contains(&Permission::All) || self.inner.contains(&required)
    }

    /// Return a `PermissionDenied` [`DomainError`] when the set lacks `required`.
    ///
    /// # Errors
    /// Returns [`DomainError`] of kind `PermissionDenied` if `required` is not granted.
    pub fn authorize(&self, required: Permission) -> Result<(), DomainError> {
        if self.has(required) {
            Ok(())
        } else {
            Err(DomainError::of(
                crate::error::ErrorKind::PermissionDenied,
                format!("missing required permission {:?}", required.as_str()),
            ))
        }
    }
}

impl FromIterator<Permission> for PermissionSet {
    fn from_iter<I: IntoIterator<Item = Permission>>(iter: I) -> Self {
        Self {
            inner: iter.into_iter().collect(),
        }
    }
}

/// Built-in role names, seeded by migration so assignment works on a fresh DB.
pub mod role {
    pub const OWNER: &str = "owner";
    pub const OPERATOR: &str = "operator";
    pub const SECURITY_ADMIN: &str = "security_admin";
    pub const VIEWER: &str = "viewer";
}

/// The grants for a built-in role, or `None` if `name` is not built-in.
#[must_use]
pub fn builtin_role_permissions(name: &str) -> Option<Vec<Permission>> {
    use Permission as P;
    Some(match name {
        role::OWNER => vec![P::All],
        role::OPERATOR => vec![
            P::VmtaRead,
            P::VmtaWrite,
            P::RoutingRead,
            P::RoutingWrite,
            P::MailRead,
            P::QueueRead,
            P::QueueControl,
            P::ServiceControl,
            P::WorkerLogsRead,
            P::DkimRead,
            P::DkimWrite,
            P::SuppressionRead,
            P::SuppressionWrite,
            P::WebhookRead,
            P::WebhookWrite,
            P::RspamdRead,
            P::DashboardRead,
            P::SettingsRead,
            P::SettingsWrite,
            P::MonitoringRead,
            P::MonitoringWrite,
            P::ClusterRead,
            P::ClusterWrite,
            P::ToolsRead,
            P::AlertsRead,
            P::AlertsWrite,
        ],
        role::SECURITY_ADMIN => vec![
            P::UserRead,
            P::UserWrite,
            P::AuditRead,
            P::DashboardRead,
            P::MailRead,
            P::QueueRead,
            P::WorkerLogsRead,
            P::InjectionRead,
            P::InjectionWrite,
            P::ClusterRead,
            P::AlertsRead,
        ],
        role::VIEWER => vec![
            P::VmtaRead,
            P::RoutingRead,
            P::MailRead,
            P::QueueRead,
            P::DkimRead,
            P::SuppressionRead,
            P::WebhookRead,
            P::RspamdRead,
            P::DashboardRead,
            P::UserRead,
            P::AuditRead,
            P::SettingsRead,
            P::WorkerLogsRead,
            P::InjectionRead,
            P::MonitoringRead,
            P::ClusterRead,
            P::ToolsRead,
            P::AlertsRead,
        ],
        _ => return None,
    })
}
