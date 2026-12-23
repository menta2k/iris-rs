//! In-memory provider for CI-safe scenarios and provider-contract conformance with no infra.
//! It advertises an empty (no live) `CapabilitySet`, so every `Live`/cluster scenario is
//! skipped against it (FR-027) while the contract and capability-skip checks still run.

use std::sync::Mutex;

use super::{
    CapabilitySet, Endpoints, EnvironmentProvider, FailureInjection, Observation, ObserveQuery,
    ProviderError,
};

#[derive(Debug, Default)]
struct State {
    up: bool,
    injected: Vec<String>,
    failures: Vec<FailureInjection>,
    reloads: usize,
}

/// Minimal provider that honors the contract in memory.
#[derive(Debug)]
pub struct StubProvider {
    caps: CapabilitySet,
    state: Mutex<State>,
}

impl StubProvider {
    pub fn new() -> Self {
        // No live capabilities: the stub cannot run a real kumod, so all live scenarios skip.
        Self {
            caps: CapabilitySet::new(),
            state: Mutex::new(State::default()),
        }
    }

    /// A stub that additionally advertises the given capabilities (for capability-skip tests).
    pub fn with_caps(caps: CapabilitySet) -> Self {
        Self {
            caps,
            state: Mutex::new(State::default()),
        }
    }
}

impl Default for StubProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvironmentProvider for StubProvider {
    fn capabilities(&self) -> CapabilitySet {
        self.caps.clone()
    }

    fn up(&self) -> Result<Endpoints, ProviderError> {
        self.state.lock().unwrap().up = true;
        self.endpoints()
    }

    fn down(&self) -> Result<(), ProviderError> {
        self.state.lock().unwrap().up = false;
        Ok(())
    }

    fn apply_and_reload(&self, _node: usize) -> Result<(), ProviderError> {
        self.state.lock().unwrap().reloads += 1;
        Ok(())
    }

    fn restart(&self, _node: usize) -> Result<(), ProviderError> {
        Ok(())
    }

    fn reload(&self, _node: usize) -> Result<(), ProviderError> {
        Ok(())
    }

    fn inject(
        &self,
        _from: &str,
        to: &str,
        _headers: &[(&str, &str)],
        _body: &str,
    ) -> Result<String, ProviderError> {
        let id = format!("stub-msg-{to}");
        self.state.lock().unwrap().injected.push(id.clone());
        Ok(id)
    }

    fn force_failure(&self, f: &FailureInjection) -> Result<(), ProviderError> {
        f.validate().map_err(ProviderError::Environment)?;
        if let Some(cap) = f.required_capability() {
            if !self.caps.contains(cap) {
                return Err(ProviderError::CapabilityAbsent(cap));
            }
        }
        self.state.lock().unwrap().failures.push(f.clone());
        Ok(())
    }

    fn clear_failure(&self, f: &FailureInjection) -> Result<(), ProviderError> {
        self.state.lock().unwrap().failures.retain(|x| x != f);
        Ok(())
    }

    fn observe(&self, query: &ObserveQuery) -> Result<Observation, ProviderError> {
        let cap = query.required_capability();
        if !self.caps.contains(cap) {
            return Err(ProviderError::CapabilityAbsent(cap));
        }
        // The stub never has live capabilities, so this is unreachable in practice; return a
        // deterministic placeholder for any future stub that opts into a capability.
        Ok(Observation::LogMatch {
            pattern: String::new(),
            found: false,
        })
    }

    fn endpoints(&self) -> Result<Endpoints, ProviderError> {
        Ok(Endpoints {
            iris_api: vec!["http://127.0.0.1:0/api/v1".to_string()],
            smtp_inject: "127.0.0.1:0".to_string(),
            http_inject: None,
        })
    }

    fn iris_get(&self, _node: usize, _path: &str) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "stub": true }))
    }

    fn iris_post(
        &self,
        _node: usize,
        _path: &str,
        _body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "stub": true, "accepted": true }))
    }

    fn iris_delete(&self, _node: usize, _path: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    fn iris_patch(
        &self,
        _node: usize,
        _path: &str,
        _body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({}))
    }
}

#[allow(dead_code)]
impl StubProvider {
    pub fn injected_count(&self) -> usize {
        self.state.lock().unwrap().injected.len()
    }
    pub fn forced_failures(&self) -> usize {
        self.state.lock().unwrap().failures.len()
    }
    pub fn reload_count(&self) -> usize {
        self.state.lock().unwrap().reloads
    }
    pub fn is_up(&self) -> bool {
        self.state.lock().unwrap().up
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Capability;

    #[test]
    fn stub_has_no_live_capabilities() {
        let p = StubProvider::new();
        assert!(p.capabilities().is_empty());
    }

    #[test]
    fn stub_honors_contract_lifecycle() {
        let p = StubProvider::new();
        p.up().unwrap();
        assert!(p.is_up());
        let id = p.inject("a@x", "b@y", &[], "hi").unwrap();
        assert!(id.contains("b@y"));
        p.force_failure(&FailureInjection::transient("b@y"))
            .unwrap();
        p.apply_and_reload(0).unwrap();
        assert_eq!(p.reload_count(), 1);
        p.down().unwrap();
        assert!(!p.is_up());
    }

    #[test]
    fn force_failure_rejects_missing_capability() {
        let p = StubProvider::new();
        let err = p
            .force_failure(&FailureInjection::PostgresDown)
            .unwrap_err();
        matches!(
            err,
            ProviderError::CapabilityAbsent(Capability::FaultInjectHostDown)
        );
    }

    #[test]
    fn with_caps_advertises_them() {
        let caps = CapabilitySet::new().with(Capability::MetricsRead);
        let p = StubProvider::with_caps(caps);
        assert!(p.capabilities().contains(Capability::MetricsRead));
    }
}
