//! A DNS whose records a test sets.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;

use async_trait::async_trait;
use iris_selftest::{DnsProbe, ProbeError, ProbeResult};

/// Without records every name is unknown to it, which is an answer.
#[derive(Debug, Default)]
pub struct FakeDns {
    txt: Mutex<HashMap<String, Vec<String>>>,
    mx: Mutex<HashMap<String, Vec<String>>>,
    ips: Mutex<HashMap<String, Vec<String>>>,
    names: Mutex<HashMap<String, Vec<String>>>,
    down: Mutex<bool>,
}

impl FakeDns {
    /// Replaces the TXT records of `name`.
    ///
    /// # Panics
    /// If another test thread panicked while using it.
    pub fn set_txt(&self, name: &str, values: &[&str]) {
        let values = values.iter().map(ToString::to_string).collect();
        self.txt.lock().unwrap().insert(name.into(), values);
    }

    /// Replaces the MX records of `name`.
    ///
    /// # Panics
    /// As [`Self::set_txt`].
    pub fn set_mx(&self, name: &str, hosts: &[&str]) {
        let hosts = hosts.iter().map(ToString::to_string).collect();
        self.mx.lock().unwrap().insert(name.into(), hosts);
    }

    /// Gives `ip` the name `name`, which leads to `back`.
    ///
    /// # Panics
    /// As [`Self::set_txt`].
    pub fn set_reverse(&self, ip: &str, name: &str, back: &str) {
        let one = |v: &str| vec![v.to_string()];
        self.names.lock().unwrap().insert(ip.into(), one(name));
        self.ips.lock().unwrap().insert(name.into(), one(back));
    }

    /// Whether it does not answer.
    ///
    /// # Panics
    /// As [`Self::set_txt`].
    pub fn set_down(&self, down: bool) {
        *self.down.lock().unwrap() = down;
    }

    fn answer(
        &self,
        records: &Mutex<HashMap<String, Vec<String>>>,
        name: &str,
    ) -> ProbeResult<Vec<String>> {
        if *self.down.lock().unwrap() {
            return Err(ProbeError::new("no answer"));
        }
        Ok(records
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_default())
    }
}

#[async_trait]
impl DnsProbe for FakeDns {
    async fn lookup_ip(&self, name: &str) -> ProbeResult<Vec<IpAddr>> {
        let ips = self.answer(&self.ips, name)?;
        Ok(ips.iter().filter_map(|ip| ip.parse().ok()).collect())
    }
    async fn reverse(&self, ip: IpAddr) -> ProbeResult<Vec<String>> {
        self.answer(&self.names, &ip.to_string())
    }
    async fn mx(&self, domain: &str) -> ProbeResult<Vec<String>> {
        self.answer(&self.mx, domain)
    }
    async fn txt(&self, name: &str) -> ProbeResult<Vec<String>> {
        self.answer(&self.txt, name)
    }
}
