//! The checks can ask chosen DNS servers instead of the resolver of this machine.

use std::net::SocketAddr;

use hickory_resolver::proto::op::{Message, MessageType};
use hickory_resolver::proto::rr::rdata::TXT;
use hickory_resolver::proto::rr::{RData, Record};
use iris_selftest::live::LiveDns;
use iris_selftest::probe::DnsProbe;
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
            reply
                .set_recursion_desired(true)
                .set_recursion_available(true);
            for q in query.queries() {
                reply.add_query(q.clone());
                reply.add_answer(Record::from_rdata(
                    q.name().clone(),
                    60,
                    RData::TXT(TXT::new(vec![text.to_string()])),
                ));
            }
            let _ = socket.send_to(&reply.to_vec().unwrap(), from).await;
        }
    });
    addr
}

#[tokio::test]
async fn the_chosen_server_is_asked() {
    let server = txt_server("from-the-chosen-server").await;
    let dns = LiveDns::with_servers(&[server]);
    let found = dns.txt("_dmarc.example.com").await.unwrap();
    assert_eq!(found, vec!["from-the-chosen-server".to_string()]);
}

#[tokio::test]
async fn a_server_that_does_not_answer_is_an_error_not_an_empty_answer() {
    // Bound and never read, so the question times out.
    let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dns = LiveDns::with_servers(&[silent.local_addr().unwrap()]);
    assert!(dns.txt("_dmarc.example.com").await.is_err());
}
