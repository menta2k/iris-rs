//! Deterministic fake probes for offline engine/check tests.
#![allow(dead_code)] // shared across test binaries; not every binary uses every helper

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;
use iris_selftest::probe::{DnsProbe, ProbeError, ProbeResult, TlsInspection, TlsProbe};

#[derive(Default)]
pub struct FakeDns {
    pub a: HashMap<String, Vec<IpAddr>>,
    pub ptr: HashMap<IpAddr, Vec<String>>,
    pub mx: HashMap<String, Vec<String>>,
    pub txt: HashMap<String, Vec<String>>,
    /// Names/keys that should error (→ unknown).
    pub errors: Vec<String>,
    /// If set, every call sleeps this long first (to exercise the engine timeout).
    pub delay: Option<Duration>,
}

impl FakeDns {
    pub fn a(mut self, host: &str, ips: &[&str]) -> Self {
        self.a.insert(
            host.into(),
            ips.iter().map(|s| s.parse().unwrap()).collect(),
        );
        self
    }
    pub fn ptr(mut self, ip: &str, names: &[&str]) -> Self {
        self.ptr.insert(
            ip.parse().unwrap(),
            names.iter().map(|s| s.to_string()).collect(),
        );
        self
    }
    pub fn mx(mut self, domain: &str, hosts: &[&str]) -> Self {
        self.mx
            .insert(domain.into(), hosts.iter().map(|s| s.to_string()).collect());
        self
    }
    pub fn txt(mut self, name: &str, vals: &[&str]) -> Self {
        self.txt
            .insert(name.into(), vals.iter().map(|s| s.to_string()).collect());
        self
    }
    pub fn with_delay(mut self, d: Duration) -> Self {
        self.delay = Some(d);
        self
    }
    async fn maybe_delay(&self) {
        if let Some(d) = self.delay {
            tokio::time::sleep(d).await;
        }
    }
}

#[async_trait]
impl DnsProbe for FakeDns {
    async fn lookup_ip(&self, host: &str) -> ProbeResult<Vec<IpAddr>> {
        self.maybe_delay().await;
        if self.errors.iter().any(|e| e == host) {
            return Err(ProbeError::new("forced error"));
        }
        Ok(self.a.get(host).cloned().unwrap_or_default())
    }
    async fn reverse(&self, ip: IpAddr) -> ProbeResult<Vec<String>> {
        self.maybe_delay().await;
        Ok(self.ptr.get(&ip).cloned().unwrap_or_default())
    }
    async fn mx(&self, domain: &str) -> ProbeResult<Vec<String>> {
        self.maybe_delay().await;
        if self.errors.iter().any(|e| e == domain) {
            return Err(ProbeError::new("forced error"));
        }
        Ok(self.mx.get(domain).cloned().unwrap_or_default())
    }
    async fn txt(&self, name: &str) -> ProbeResult<Vec<String>> {
        self.maybe_delay().await;
        if self.errors.iter().any(|e| e == name) {
            return Err(ProbeError::new("forced error"));
        }
        Ok(self.txt.get(name).cloned().unwrap_or_default())
    }
}

/// A fake TLS probe that returns a fixed inspection.
pub struct FakeTls(pub TlsInspection);

#[async_trait]
impl TlsProbe for FakeTls {
    async fn inspect_endpoint(&self, _hostname: &str, _target: &str) -> TlsInspection {
        self.0.clone()
    }
    async fn inspect_cert_file(&self, _path: &str, _hostname: &str) -> TlsInspection {
        self.0.clone()
    }
}
