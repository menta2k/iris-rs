//! Spec 022 — the report about KumoMTA and rspamd.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::node_services::{NodeReport, NodeServices, NodeServicesRepository};
use iris_core::DomainResult;
use iris_mta::StubMta;
use iris_workers::{Job, NodeServicesJob};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Default)]
struct Repo(Mutex<Option<NodeServices>>);

#[async_trait]
impl NodeServicesRepository for Repo {
    async fn report(&self, node_id: &str, state: &NodeServices) -> DomainResult<()> {
        assert_eq!(node_id, "n1");
        *self.0.lock().unwrap() = Some(state.clone());
        Ok(())
    }
    async fn list(&self) -> DomainResult<Vec<NodeReport>> {
        Ok(vec![])
    }
}

async fn reported(rspamd: &str) -> NodeServices {
    let repo = Arc::new(Repo::default());
    let mta = Arc::new(StubMta::new("", false));
    let job = NodeServicesJob::new("n1".into(), mta, rspamd, repo.clone());
    job.tick().await.unwrap();
    let state = repo.0.lock().unwrap().take();
    state.unwrap()
}

/// Answers one request with `status`, and gives what was asked.
async fn rspamd(status: &'static str) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let asked = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 1024];
        let n = stream.read(&mut request).await.unwrap();
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        stream.write_all(answer.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&request[..n]).into_owned()
    });
    (url, asked)
}

#[tokio::test]
async fn rspamd_is_asked_only_if_it_is_used() {
    let off = reported("").await;
    assert!(off.mta.stub && !off.rspamd.used && off.rspamd.problem.is_none());

    let (url, asked) = rspamd("200 OK").await;
    let works = reported(&url).await;
    assert!(works.rspamd.used && works.rspamd.problem.is_none());
    assert!(asked.await.unwrap().starts_with("GET /ping "));

    let (url, _asked) = rspamd("503 Busy").await;
    assert_eq!(reported(&url).await.rspamd.problem.unwrap(), "HTTP 503");

    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let down = reported(&format!("http://user:secret@{address}")).await;
    assert_eq!(down.rspamd.problem.unwrap(), "no connection");
}
