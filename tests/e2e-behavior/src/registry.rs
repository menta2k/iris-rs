//! Scenario registry, tags, and the capability-matching runner (spec 005 data-model.md:
//! Tag, Scenario). A scenario carries exactly one tag per axis and the capabilities it needs;
//! the runner decides Selected vs Skipped(reason) against a provider's CapabilitySet (FR-027).

use crate::provider::{Capability, CapabilitySet, EnvironmentProvider};

/// Which pass a scenario belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    Standalone,
    Cluster,
}

/// Whether a scenario needs live infra or can run in CI with no infra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    Live,
    CiSafe,
}

/// Which user story (or cross-cutting role) a scenario serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Story {
    Us1,
    Us2,
    Us3,
    Us4,
    Us5,
    Us6,
    Us7,
    Us8,
    /// Foundational / meta scenarios (e.g. the provider-contract conformance check).
    Meta,
}

/// Exactly one tag per axis (data-model.md: Tag).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tags {
    pub pass: Pass,
    pub liveness: Liveness,
    pub story: Story,
}

impl Tags {
    /// Space-separated tokens for `--list` output and tag filtering.
    pub fn tokens(&self) -> Vec<&'static str> {
        let pass = match self.pass {
            Pass::Standalone => "standalone",
            Pass::Cluster => "cluster",
        };
        let live = match self.liveness {
            Liveness::Live => "live",
            Liveness::CiSafe => "ci-safe",
        };
        let story = match self.story {
            Story::Us1 => "US1",
            Story::Us2 => "US2",
            Story::Us3 => "US3",
            Story::Us4 => "US4",
            Story::Us5 => "US5",
            Story::Us6 => "US6",
            Story::Us7 => "US7",
            Story::Us8 => "US8",
            Story::Meta => "meta",
        };
        vec![pass, live, story]
    }
}

/// A behavioral scenario: its identity, tags, required capabilities, and runnable body.
#[derive(Debug)]
pub struct Scenario {
    pub id: &'static str,
    pub title: &'static str,
    pub tags: Tags,
    pub required: Vec<Capability>,
    /// The check. Returns Ok(()) on pass, Err(reason) on behavioral failure.
    pub run: fn(&dyn EnvironmentProvider) -> anyhow::Result<()>,
}

impl Scenario {
    /// Structural validation (data-model.md: Scenario invariants).
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty() {
            return Err("scenario id must be non-empty".into());
        }
        // A cluster scenario must require MultiNode.
        if self.tags.pass == Pass::Cluster && !self.required.contains(&Capability::MultiNode) {
            return Err(format!(
                "{}: cluster scenario must require Capability::MultiNode",
                self.id
            ));
        }
        // A live scenario must require a real kumod.
        if self.tags.liveness == Liveness::Live && !self.required.contains(&Capability::RealKumod) {
            return Err(format!(
                "{}: live scenario must require Capability::RealKumod",
                self.id
            ));
        }
        Ok(())
    }
}

/// Validate a whole registry: each scenario valid, and ids unique.
pub fn validate_registry(scenarios: &[Scenario]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for s in scenarios {
        s.validate()?;
        if !seen.insert(s.id) {
            return Err(format!("duplicate scenario id: {}", s.id));
        }
    }
    Ok(())
}

/// The runner's decision for a scenario against a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    Selected,
    Skipped(String),
}

/// Decide whether a scenario runs against a provider, or is skipped with a reason (FR-027).
pub fn select(caps: &CapabilitySet, scenario: &Scenario) -> Selection {
    let missing = caps.missing(&scenario.required);
    if missing.is_empty() {
        Selection::Selected
    } else {
        let tokens: Vec<&str> = missing.iter().map(|c| c.token()).collect();
        Selection::Skipped(format!("missing capabilities: {}", tokens.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop(_: &dyn EnvironmentProvider) -> anyhow::Result<()> {
        Ok(())
    }

    fn scenario(id: &'static str, tags: Tags, required: Vec<Capability>) -> Scenario {
        Scenario {
            id,
            title: id,
            tags,
            required,
            run: noop,
        }
    }

    const STANDALONE_LIVE_US1: Tags = Tags {
        pass: Pass::Standalone,
        liveness: Liveness::Live,
        story: Story::Us1,
    };

    #[test]
    fn valid_live_scenario_requires_real_kumod() {
        let ok = scenario("a", STANDALONE_LIVE_US1, vec![Capability::RealKumod]);
        assert!(ok.validate().is_ok());
        let bad = scenario("b", STANDALONE_LIVE_US1, vec![]);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn cluster_scenario_requires_multi_node() {
        let tags = Tags {
            pass: Pass::Cluster,
            liveness: Liveness::Live,
            story: Story::Us6,
        };
        let bad = scenario("c", tags, vec![Capability::RealKumod]);
        assert!(bad.validate().is_err());
        let ok = scenario(
            "c",
            tags,
            vec![Capability::RealKumod, Capability::MultiNode],
        );
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn registry_rejects_duplicate_ids() {
        let a = scenario("dup", STANDALONE_LIVE_US1, vec![Capability::RealKumod]);
        let b = scenario("dup", STANDALONE_LIVE_US1, vec![Capability::RealKumod]);
        assert!(validate_registry(&[a, b]).is_err());
    }

    #[test]
    fn select_skips_when_capability_absent() {
        let caps = CapabilitySet::new().with(Capability::RealKumod);
        let s = scenario(
            "needs-proxy",
            STANDALONE_LIVE_US1,
            vec![Capability::RealKumod, Capability::SocksProxy],
        );
        match select(&caps, &s) {
            Selection::Skipped(reason) => assert!(reason.contains("socks-proxy")),
            other => panic!("expected skip, got {other:?}"),
        }
    }

    #[test]
    fn select_runs_when_satisfied() {
        let caps = CapabilitySet::new()
            .with(Capability::RealKumod)
            .with(Capability::SocksProxy);
        let s = scenario(
            "ok",
            STANDALONE_LIVE_US1,
            vec![Capability::RealKumod, Capability::SocksProxy],
        );
        assert_eq!(select(&caps, &s), Selection::Selected);
    }

    #[test]
    fn tag_tokens_one_per_axis() {
        let t = STANDALONE_LIVE_US1.tokens();
        assert_eq!(t, vec!["standalone", "live", "US1"]);
    }
}
