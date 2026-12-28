//! Where a routing rule sends mail: a VMTA group, or a single VMTA.

use iris_core::DomainError;

use crate::state::Services;

/// Mail for a target that does not exist would stay in the queue.
pub(super) async fn check(svc: &Services, enabled: bool, name: &str) -> Result<(), DomainError> {
    let name = name.trim();
    if !enabled {
        return Ok(());
    }
    let groups = svc.outbound.list_vmta_groups().await?;
    if groups.iter().any(|g| g.name == name) {
        return Ok(());
    }
    let vmtas = svc.outbound.list_vmtas().await?;
    if vmtas.iter().any(|v| v.name == name) {
        return Ok(());
    }
    Err(DomainError::validation(format!(
        "egress_pool: there is no VMTA group or VMTA with the name '{name}'"
    )))
}
