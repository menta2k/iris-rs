//! The checks ask the DNS servers chosen in the global settings.

use std::net::SocketAddr;
use std::sync::Arc;

use hickory_resolver::proto::op::{Message, MessageType};
use hickory_resolver::proto::rr::rdata::TXT;
use hickory_resolver::proto::rr::{RData, Record};
use iris_core::entity::GlobalSettings;
use iris_selftest::probe::DnsProbe;
use iris_testkit::FakeSettings;
use iris_workers::{CheckDns, SettingsProvider};
use tokio::net::UdpSocket;

/// A DNS server that answers every question with one TXT record.
async fn txt_server(text: &'static str) -> SocketAddr {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 1500];
        while let Ok((n, from)) = socket.recv_from(&mut buf).await {
            let Ok(query) = Message::from_vec(&buf[..n]) else {
                continue;
            };
            let mut reply = Message::new();
            reply
                .set_id(query.id())
                .set_message_type(MessageType::Response);
            for q in query.queries() {
                reply.add_query(q.clone());
                let text = RData::TXT(TXT::new(vec![text.to_string()]));
                reply.add_answer(Record::from_rdata(q.name().clone(), 60, text));
            }
            let _ = socket.send_to(&reply.to_vec().unwrap(), from).await;
        }
    });
    addr
}

fn dns(servers: Vec<String>) -> CheckDns {
    let settings = GlobalSettings {
        check_dns_servers: servers,
        ..GlobalSettings::default()
    };
    CheckDns::new(Arc::new(SettingsProvider::new(Arc::new(
        FakeSettings::new(settings),
    ))))
}

#[tokio::test]
async fn the_servers_of_the_settings_are_asked() {
    let server = txt_server("from-the-settings").await;
    let found = dns(vec![server.to_string()])
        .txt("_dmarc.example.com")
        .await
        .unwrap();
    assert_eq!(found, vec!["from-the-settings".to_string()]);
}

#[tokio::test]
async fn a_stored_value_that_is_no_address_is_an_error_and_not_a_wrong_answer() {
    let error = dns(vec!["nonsense".into()])
        .txt("example.com")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("nonsense"), "{error}");
}
