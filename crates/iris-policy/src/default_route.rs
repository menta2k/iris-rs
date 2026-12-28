//! Where mail goes that no routing rule matches (spec 027).

use iris_core::ConfigCatalog;

/// The name of the default route if mail can be sent through it, and otherwise nothing:
/// mail for a group without an address would wait.
pub(crate) fn resolve(catalog: &ConfigCatalog) -> String {
    match problem(catalog) {
        Some(problem) => {
            tracing::warn!("the default route is not used: {problem}");
            String::new()
        }
        None => catalog.default_route.clone(),
    }
}

/// Why the default route cannot be used, if one is set.
pub(crate) fn problem(catalog: &ConfigCatalog) -> Option<String> {
    let name = catalog.default_route.as_str();
    if name.is_empty() {
        return None;
    }
    // As for a rule, a group comes before a VMTA with the same name.
    if let Some(group) = catalog.vmta_groups.iter().find(|g| g.name == name) {
        let sends = group
            .members
            .iter()
            .any(|m| catalog.vmtas.iter().any(|v| v.id == m.vmta_id && v.enabled));
        return match (group.enabled, sends) {
            (false, _) => Some(format!("the VMTA group {name} is disabled")),
            (true, false) => Some(format!("the VMTA group {name} has no enabled VMTA")),
            (true, true) => None,
        };
    }
    match catalog.vmtas.iter().find(|v| v.name == name) {
        Some(v) if v.enabled => None,
        Some(_) => Some(format!("the VMTA {name} is disabled")),
        None => Some(format!("there is no VMTA or VMTA group {name}")),
    }
}
