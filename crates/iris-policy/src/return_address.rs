//! Which bounce domains signed return addresses use (spec 026).

use iris_core::return_address::{expand, is_pattern, SIGNATURE_LEN};
use iris_core::snapshot::BounceDomainMapping;
use iris_core::{is_valid_domain, ConfigCatalog, DomainError, DomainResult, VerpSettings};

use crate::snapshot::key_folder;

/// On every node. DKIM key files have at least two dots, so none can be this one.
fn key_path() -> String {
    format!("{}/iris-return-address.key", key_folder())
}

/// The settings for the policy, from those of the configuration file and the saved ones.
pub(crate) fn resolve(configured: &VerpSettings, catalog: &ConfigCatalog) -> VerpSettings {
    let saved = catalog.bounce_domain.trim().to_lowercase();
    if catalog.signed_return_addresses {
        return for_cluster(configured, catalog, &saved);
    }
    let mut verp = configured.clone();
    if !verp.enabled || saved.is_empty() {
        return verp;
    }
    // Earlier versions stored this setting unchecked, and never used it.
    if is_valid_domain(&saved) {
        let configured = std::mem::replace(&mut verp.default_bounce_domain, saved);
        if !configured.is_empty() && configured != verp.default_bounce_domain {
            verp.accepted_domains.push(configured);
        }
    } else {
        tracing::warn!("the saved bounce domain is not a domain name and is ignored");
    }
    verp
}

/// The saved settings replace those of the configuration file, but bounces to the domains
/// that it names are still on their way.
fn for_cluster(configured: &VerpSettings, catalog: &ConfigCatalog, saved: &str) -> VerpSettings {
    let mut verp = VerpSettings {
        enabled: true,
        hmac_len: SIGNATURE_LEN,
        key_path: key_path(),
        ..VerpSettings::default()
    };
    let usable = |domain: &String| match other_use(catalog, domain) {
        Some(other) => {
            tracing::warn!("{domain} is not used for bounces: it is {other}");
            false
        }
        None => true,
    };
    if is_pattern(saved) {
        verp.domain_map = sending_domains(catalog)
            .filter_map(|from| {
                Some(BounceDomainMapping {
                    bounce_domain: expand(saved, &from).filter(usable)?,
                    from_domain: from,
                })
            })
            .collect();
        verp.domain_map
            .sort_by(|a, b| a.from_domain.cmp(&b.from_domain));
    } else if is_valid_domain(saved) {
        verp.default_bounce_domain = Some(saved.to_string()).filter(usable).unwrap_or_default();
    }
    if configured.enabled {
        let mut earlier: Vec<String> = configured
            .domain_map
            .iter()
            .map(|m| &m.bounce_domain)
            .chain([&configured.default_bounce_domain])
            .filter(|d| !d.is_empty())
            .cloned()
            .collect();
        earlier.sort();
        earlier.dedup();
        verp.accepted_domains = earlier;
    }
    verp
}

fn sending_domains(catalog: &ConfigCatalog) -> impl Iterator<Item = String> + '_ {
    catalog
        .dkim
        .iter()
        .filter(|d| d.enabled)
        .map(|d| d.domain.to_lowercase())
}

/// What else `domain` is. All mail to a bounce domain is taken as a bounce.
fn other_use(catalog: &ConfigCatalog, domain: &str) -> Option<&'static str> {
    if catalog
        .dkim
        .iter()
        .any(|d| d.domain.eq_ignore_ascii_case(domain))
    {
        return Some("a sending domain (DKIM)");
    }
    let of_route = |value: &str| value.rsplit('@').next().unwrap_or_default().to_string();
    catalog
        .inbound_routes
        .iter()
        .any(|r| of_route(r.route.domain.trim()).eq_ignore_ascii_case(domain))
        .then_some("the domain of an inbound route")
}

/// Why a domain that `bounce_domain` leads to cannot be used, if there is one.
pub(crate) fn problem(catalog: &ConfigCatalog, bounce_domain: &str) -> Option<String> {
    let wanted: Vec<String> = if is_pattern(bounce_domain) {
        sending_domains(catalog)
            .filter_map(|from| expand(bounce_domain, &from))
            .collect()
    } else {
        vec![bounce_domain.to_string()]
    };
    wanted.iter().find_map(|domain| {
        let other = other_use(catalog, domain)?;
        Some(format!(
            "{domain} is {other}. All mail to a bounce domain is taken as a bounce, \
             so choose one that is used for nothing else"
        ))
    })
}

pub(crate) fn check(catalog: &ConfigCatalog, bounce_domain: &str) -> DomainResult<()> {
    match problem(catalog, bounce_domain) {
        Some(problem) => Err(DomainError::validation(problem)),
        None => Ok(()),
    }
}
