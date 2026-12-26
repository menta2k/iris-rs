//! A TCP proxy in front of the test Redis that can be stopped and started, so a
//! test can take "Redis" away without disturbing the tests running beside it.

use std::net::SocketAddr;
use std::sync::Mutex;

use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};

/// See the module documentation. Stopping it also cuts open connections.
#[derive(Debug)]
pub struct RedisProxy {
    addr: SocketAddr,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl RedisProxy {
    /// Reserve an address, with nothing listening on it yet.
    ///
    /// # Panics
    /// If no local port is available.
    pub async fn stopped() -> Self {
        let probe = TcpListener::bind("127.0.0.1:0").await.expect("free port");
        Self {
            addr: probe.local_addr().expect("local addr"),
            task: Mutex::new(None),
        }
    }

    /// A proxy that is already forwarding.
    pub async fn started() -> Self {
        let proxy = Self::stopped().await;
        proxy.start().await;
        proxy
    }

    /// The URL clients should use.
    #[must_use]
    pub fn url(&self) -> String {
        format!("redis://{}", self.addr)
    }

    /// Begin forwarding to the test Redis.
    ///
    /// # Panics
    /// If the reserved address was taken by someone else.
    pub async fn start(&self) {
        let target = crate::test_redis_url()
            .trim_start_matches("redis://")
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let listener = TcpListener::bind(self.addr).await.expect("rebind proxy");
        let task = tokio::spawn(async move {
            // Dropping the set aborts every open connection.
            let mut connections = JoinSet::new();
            while let Ok((mut client, _)) = listener.accept().await {
                let target = target.clone();
                connections.spawn(async move {
                    if let Ok(mut server) = TcpStream::connect(target).await {
                        let _ = copy_bidirectional(&mut client, &mut server).await;
                    }
                });
            }
        });
        *self.task.lock().expect("proxy lock") = Some(task);
    }

    /// Stop listening and cut every connection.
    ///
    /// # Panics
    /// If the proxy lock is poisoned.
    pub async fn stop(&self) {
        let task = self.task.lock().expect("proxy lock").take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
    }
}
