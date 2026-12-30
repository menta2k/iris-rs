//! The HTTP ports: one for the admin API, and optionally one for injection
//! (spec 035).

use anyhow::Context;
use iris_api::{build_injection_router, build_router, AppState};
use iris_config::Config;
use tokio::net::TcpListener;

/// `:8080` means every address.
pub fn normalize(addr: &str) -> String {
    let addr = addr.trim();
    if addr.starts_with(':') {
        format!("0.0.0.0{addr}")
    } else {
        addr.to_string()
    }
}

#[derive(Debug)]
pub struct Ports {
    admin: TcpListener,
    injection: Option<TcpListener>,
}

async fn open(what: &str, addr: &str) -> anyhow::Result<TcpListener> {
    let addr = normalize(addr);
    TcpListener::bind(&addr)
        .await
        .with_context(|| format!("{what} cannot listen on {addr}"))
}

impl Ports {
    /// Opens all ports, so that a port in use stops the start instead of leaving out
    /// a part of Iris.
    pub async fn open(cfg: &Config) -> anyhow::Result<Self> {
        let admin = open("the admin API (server.http.addr)", &cfg.server.http.addr).await?;
        let injection = match cfg.injection.own_address() {
            Some(addr) => Some(open("injection (injection.http_addr)", addr).await?),
            None => None,
        };
        Ok(Self { admin, injection })
    }

    /// Where injection listens, if it has a port of its own.
    pub fn injection_address(&self) -> Option<String> {
        let listener = self.injection.as_ref()?;
        Some(listener.local_addr().ok()?.to_string())
    }

    /// Runs until one of the ports fails.
    pub async fn serve(self, state: AppState) -> std::io::Result<()> {
        tracing::info!("HTTP listening on {}", self.admin.local_addr()?);
        let admin = build_router(state.clone());
        let Some(injection) = self.injection else {
            tracing::info!("injection is on the same port");
            return axum::serve(self.admin, admin).await;
        };
        tracing::info!("injection listening on {}", injection.local_addr()?);
        tokio::select! {
            served = axum::serve(self.admin, admin) => served,
            served = axum::serve(injection, build_injection_router(state)) => served,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_port_in_use_is_named() {
        let used = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = Config::default();
        cfg.server.http.addr = "127.0.0.1:0".into();
        let ports = Ports::open(&cfg).await.unwrap();
        assert!(ports.injection_address().is_none());

        cfg.injection.http_addr = used.local_addr().unwrap().to_string();
        let error = Ports::open(&cfg).await.unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains("injection.http_addr"), "{error}");

        cfg.injection.http_addr = "127.0.0.1:0".into();
        let own = Ports::open(&cfg).await.unwrap().injection_address();
        assert!(own.unwrap().starts_with("127.0.0.1:"));
    }

    #[test]
    fn a_port_alone_means_every_address() {
        assert_eq!(normalize(" :8025"), "0.0.0.0:8025");
        assert_eq!(normalize("127.0.0.1:8025"), "127.0.0.1:8025");
    }
}
