//! Deterministic Lua rendering (spec FR-018, research §1). A sorted
//! [`ConfigSnapshot`] renders to byte-identical Lua via a minijinja template;
//! checksums and the lint gate are computed on the result.

use iris_core::{ConfigSnapshot, DomainError, DomainResult, RenderedPolicy};
use minijinja::{context, Environment};

use crate::checksum::checksums;
use crate::lint::lint;

const TEMPLATE: &str = include_str!("templates/policy.lua.jinja");

/// Map iris's TLS-mode vocabulary (`opportunistic`, `require`, `disabled`, …)
/// to KumoMTA's `enable_tls` enum (`Opportunistic`, `Required`, `Disabled`, …),
/// case-insensitively. Unknown values pass through unchanged so an already-valid
/// kumod enum (or a future value) is preserved rather than silently mangled.
fn tls_enum(value: String) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "opportunistic" => "Opportunistic",
        "opportunistic_insecure" | "opportunisticinsecure" | "relax" => "OpportunisticInsecure",
        "require" | "required" => "Required",
        "require_insecure" | "required_insecure" | "requiredinsecure" => "RequiredInsecure",
        "disabled" | "disable" | "off" | "none" => "Disabled",
        _ => return value,
    }
    .to_string()
}

fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    // `lstrip_blocks`/`trim_blocks` keep the output stable and readable.
    env.set_lstrip_blocks(true);
    env.set_trim_blocks(true);
    env.add_filter("tls_enum", tls_enum);
    env.add_template("policy", TEMPLATE)
        .expect("policy template compiles");
    env
}

/// Render a snapshot into a [`RenderedPolicy`] (content + checksums + lint).
/// The snapshot is sorted first so output is deterministic.
///
/// # Errors
/// Returns an internal error only if templating itself fails (a bug).
pub fn render(snapshot: &ConfigSnapshot) -> DomainResult<RenderedPolicy> {
    let snap = snapshot.clone().sorted();
    let env = environment();
    let tmpl = env.get_template("policy").expect("template present");
    let content = tmpl
        .render(context! {
            listeners => snap.listeners,
            vmtas => snap.vmtas,
            vmta_groups => snap.vmta_groups,
            routing_rules => snap.routing_rules,
            dkim_signers => snap.dkim_signers,
            tls_policies => snap.tls_policies,
            inbound_routes => snap.inbound_routes,
            global => snap.global,
        })
        .map_err(|e| DomainError::internal(format!("policy render: {e}")))?;
    // Normalize a trailing newline so checksums are stable across templating tweaks.
    let content = format!("{}\n", content.trim_end());

    let (checksum, init_checksum) = checksums(&content);
    let lint_issues = lint(&content);
    Ok(RenderedPolicy {
        content,
        checksum,
        init_checksum,
        lint_issues,
    })
}
