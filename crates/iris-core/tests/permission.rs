//! T012 — unit tests for the permission model: wildcard, explicit grant, deny,
//! round-trip parsing, and built-in role grants.

use iris_core::error::ErrorKind;
use iris_core::permission::{builtin_role_permissions, role};
use iris_core::{Permission, PermissionSet};

#[test]
fn wildcard_grants_everything() {
    let set = PermissionSet::from_iter([Permission::All]);
    assert!(set.has(Permission::VmtaWrite));
    assert!(set.has(Permission::UserWrite));
    assert!(set.authorize(Permission::ServiceControl).is_ok());
}

#[test]
fn explicit_grant_and_deny() {
    let set = PermissionSet::from_iter([Permission::MailRead, Permission::QueueRead]);
    assert!(set.has(Permission::MailRead));
    assert!(set.has(Permission::QueueRead));
    assert!(
        !set.has(Permission::VmtaWrite),
        "ungranted permission must be denied"
    );
}

#[test]
fn authorize_returns_permission_denied() {
    let set = PermissionSet::from_iter([Permission::MailRead]);
    let err = set.authorize(Permission::VmtaWrite).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::PermissionDenied);
    assert_eq!(err.code, "PERMISSION_DENIED");
}

#[test]
fn parse_round_trip_for_every_permission() {
    let all = [
        Permission::VmtaRead,
        Permission::VmtaWrite,
        Permission::RoutingRead,
        Permission::RoutingWrite,
        Permission::MailRead,
        Permission::QueueRead,
        Permission::QueueControl,
        Permission::ServiceControl,
        Permission::WorkerLogsRead,
        Permission::DkimRead,
        Permission::DkimWrite,
        Permission::SuppressionRead,
        Permission::SuppressionWrite,
        Permission::WebhookRead,
        Permission::WebhookWrite,
        Permission::RspamdRead,
        Permission::UserRead,
        Permission::UserWrite,
        Permission::AuditRead,
        Permission::DashboardRead,
        Permission::SettingsRead,
        Permission::SettingsWrite,
        Permission::InjectionRead,
        Permission::InjectionWrite,
        Permission::MonitoringRead,
        Permission::MonitoringWrite,
        Permission::ClusterRead,
        Permission::ClusterWrite,
        Permission::ToolsRead,
        Permission::AlertsRead,
        Permission::AlertsWrite,
        Permission::All,
    ];
    for p in all {
        assert_eq!(
            Permission::parse(p.as_str()),
            Some(p),
            "round-trip failed for {}",
            p.as_str()
        );
    }
    assert_eq!(Permission::parse("nope:read"), None);
}

#[test]
fn from_strings_ignores_unknown() {
    let set = PermissionSet::from_strings(["mail:read", "bogus:perm", "queue:read"]);
    assert!(set.has(Permission::MailRead));
    assert!(set.has(Permission::QueueRead));
    assert!(!set.has(Permission::VmtaRead));
}

#[test]
fn owner_is_wildcard_only() {
    let owner = builtin_role_permissions(role::OWNER).unwrap();
    assert_eq!(owner, vec![Permission::All]);
}

#[test]
fn viewer_is_read_only_no_writes() {
    let viewer = builtin_role_permissions(role::VIEWER).unwrap();
    let set: PermissionSet = viewer.into_iter().collect();
    assert!(set.has(Permission::MailRead));
    assert!(!set.has(Permission::VmtaWrite));
    assert!(!set.has(Permission::ServiceControl));
    assert!(!set.has(Permission::All));
}

#[test]
fn operator_can_control_service_but_not_manage_users() {
    let ops: PermissionSet = builtin_role_permissions(role::OPERATOR)
        .unwrap()
        .into_iter()
        .collect();
    assert!(ops.has(Permission::ServiceControl));
    assert!(ops.has(Permission::SettingsWrite));
    assert!(!ops.has(Permission::UserWrite));
}

#[test]
fn unknown_role_is_none() {
    assert!(builtin_role_permissions("nope").is_none());
}
