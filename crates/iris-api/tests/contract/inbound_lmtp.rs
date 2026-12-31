//! Spec 042 — inbound routes that deliver to a mailbox server over LMTP.

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::support::Harness;

const URI: &str = "/api/v1/inbound-routes";

fn route(destination: &str) -> Value {
    json!({ "domain": "example.test", "kind": "lmtp", "destination": destination })
}

/// A server that greets and answers `LHLO` like a mailbox server.
async fn mailbox_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.write_all(b"220 box.test Dovecot ready.\r\n").await;
            let mut buf = [0u8; 256];
            while matches!(stream.read(&mut buf).await, Ok(n) if n > 0) {
                if stream.write_all(b"250 box.test\r\n").await.is_err() {
                    break;
                }
            }
        }
    });
    port
}

#[tokio::test]
async fn an_lmtp_route_is_saved_and_listed() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, r) = h
        .request("POST", URI, Some(&t), Some(route("Mail.Internal:24")))
        .await;
    assert_eq!(status, 201, "{r}");
    assert_eq!(r["data"]["kind"], "lmtp");
    assert_eq!(r["data"]["destination"], "Mail.Internal:24");
    let id = r["data"]["id"].as_str().unwrap().to_string();

    let (status, r) = h.request("GET", URI, Some(&t), None).await;
    assert_eq!(status, 200);
    assert_eq!(r["data"][0]["type"], "lmtp");

    let body = route("10.0.0.5:2424");
    let (status, r) = h
        .request("PATCH", &format!("{URI}/{id}"), Some(&t), Some(body))
        .await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["data"]["destination"], "10.0.0.5:2424");
}

#[tokio::test]
async fn a_destination_that_is_not_host_and_port_is_refused() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    for bad in [
        "mail.internal",
        "mail.internal:0",
        "mail.internal:70000",
        "/var/run/dovecot/lmtp",
        "mail internal:24",
        "x' } os.exit() --:24",
        "127.1:24",
        "mail.internal:+24",
        "",
    ] {
        let (status, r) = h.request("POST", URI, Some(&t), Some(route(bad))).await;
        assert_eq!(status, 400, "{bad}: {r}");
    }
    let mut signed = route("mail.internal:24");
    signed["webhook_sign"] = json!(true);
    signed["webhook_secret"] = json!("s3cret-value");
    let (status, r) = h.request("POST", URI, Some(&t), Some(signed)).await;
    assert_eq!(status, 400, "{r}");
}

#[tokio::test]
async fn the_policy_delivers_the_route_over_lmtp() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (_, before) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
        .await;
    assert!(!before.to_string().contains("lmtp"));
    let (status, _) = h
        .request("POST", URI, Some(&t), Some(route("mail.internal:24")))
        .await;
    assert_eq!(status, 201);
    let (_, after) = h
        .request("GET", "/api/v1/kumo-config/preview", Some(&t), None)
        .await;
    let policy = after.to_string();
    assert!(
        policy.contains("use_lmtp = true, smtp_port = 24"),
        "{policy}"
    );
    assert!(policy.contains("mx_list = { 'mail.internal' }"), "{policy}");
}

#[tokio::test]
async fn the_server_of_a_route_can_be_tested() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let port = mailbox_server().await;
    let body = route(&format!("127.0.0.1:{port}"));
    let (_, r) = h.request("POST", URI, Some(&t), Some(body)).await;
    let test = format!("{URI}/{}/test", r["data"]["id"].as_str().unwrap());

    let (status, r) = h.request("POST", &test, Some(&t), None).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["data"]["ok"], true, "{r}");
    assert_eq!(r["data"]["greeting"], "220 box.test Dovecot ready.");

    // The request cannot choose what is connected to.
    let other = json!({ "destination": "127.0.0.1:1", "host": "127.0.0.1", "port": 1 });
    let (status, r) = h.request("POST", &test, Some(&t), Some(other)).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(r["data"]["ok"], true, "{r}");

    let viewer = h.token_for_role("viewer").await;
    let (status, _) = h.request("POST", &test, Some(&viewer), None).await;
    assert_eq!(status, 403);
    let (status, _) = h.request("POST", &test, None, None).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_server_that_does_not_answer_is_reported_with_the_reason() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let body = route(&format!("127.0.0.1:{closed}"));
    let (_, r) = h.request("POST", URI, Some(&t), Some(body)).await;
    let test = format!("{URI}/{}/test", r["data"]["id"].as_str().unwrap());
    let (status, r) = h.request("POST", &test, Some(&t), None).await;
    assert_eq!(status, 200, "{r}");
    assert_eq!(
        r["data"],
        json!({ "ok": false, "reason": "connection refused" })
    );

    // Self Test names the route.
    let (status, r) = h
        .request("POST", "/api/v1/tools/self-test", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{r}");
    let report = r.to_string();
    assert!(report.contains("Mailbox server (LMTP)"), "{report}");
    assert!(report.contains(&format!("example.test to 127.0.0.1:{closed}")));
}

#[tokio::test]
async fn only_an_lmtp_route_can_be_tested() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let body = json!({ "domain": "a.test", "kind": "forward", "destination": "relay.test:25" });
    let (_, r) = h.request("POST", URI, Some(&t), Some(body)).await;
    let test = format!("{URI}/{}/test", r["data"]["id"].as_str().unwrap());
    let (status, r) = h.request("POST", &test, Some(&t), None).await;
    assert_eq!(status, 409, "{r}");
    assert_eq!(r["error"]["code"], "NOT_LMTP");
    let missing = format!("{URI}/00000000-0000-0000-0000-000000000000/test");
    let (status, _) = h.request("POST", &missing, Some(&t), None).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn one_server_is_not_shared_with_another_port_or_delivery() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let lmtp = |domain: &str, destination: &str| json!({ "domain": domain, "kind": "lmtp", "destination": destination });
    let (status, first) = h
        .request(
            "POST",
            URI,
            Some(&t),
            Some(lmtp("a.test", "box.internal:24")),
        )
        .await;
    assert_eq!(status, 201, "{first}");
    // The same server and port for another domain is fine.
    let (status, r) = h
        .request(
            "POST",
            URI,
            Some(&t),
            Some(lmtp("b.test", "BOX.internal:24")),
        )
        .await;
    assert_eq!(status, 201, "{r}");
    let (status, r) = h
        .request(
            "POST",
            URI,
            Some(&t),
            Some(lmtp("c.test", "box.internal:2424")),
        )
        .await;
    assert_eq!(status, 400, "{r}");
    assert!(r["error"]["message"]
        .as_str()
        .unwrap()
        .contains("box.internal"));
    let forward =
        json!({ "domain": "d.test", "kind": "forward", "destination": "box.internal:25" });
    let (status, r) = h.request("POST", URI, Some(&t), Some(forward)).await;
    assert_eq!(status, 400, "{r}");
    // Another port is refused while b.test still uses port 24; saving it as it is works.
    let id = first["data"]["id"].as_str().unwrap();
    let uri = format!("{URI}/{id}");
    let moved = lmtp("a.test", "box.internal:2424");
    let (status, r) = h.request("PATCH", &uri, Some(&t), Some(moved)).await;
    assert_eq!(status, 400, "{r}");
    let same = lmtp("a.test", "box.internal:24");
    let (status, r) = h.request("PATCH", &uri, Some(&t), Some(same)).await;
    assert_eq!(status, 200, "{r}");
    let other =
        json!({ "domain": "e.test", "kind": "forward", "destination": "relay.internal:25" });
    let (status, r) = h.request("POST", URI, Some(&t), Some(other)).await;
    assert_eq!(status, 201, "{r}");
}

#[tokio::test]
async fn self_test_names_routes_only_to_those_who_may_read_them() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (status, _) = h
        .request("POST", URI, Some(&t), Some(route("127.0.0.1:1")))
        .await;
    assert_eq!(status, 201);
    let viewer = h.token_for_role("viewer").await;
    h.exec(
        "DELETE FROM role_permissions WHERE permission IN ('webhook:read', '*')
           AND role_id = (SELECT id FROM roles WHERE name = 'viewer')",
    )
    .await;
    h.exec(
        "INSERT INTO role_permissions SELECT id, 'tools:read' FROM roles WHERE name = 'viewer'
         ON CONFLICT DO NOTHING",
    )
    .await;
    let viewer_again = h.token_for_role("viewer").await;
    for token in [viewer, viewer_again] {
        let (status, r) = h
            .request("POST", "/api/v1/tools/self-test", Some(&token), None)
            .await;
        if status == 200 && !token_reads_routes(&h, &token).await {
            assert!(!r.to_string().contains("Mailbox server (LMTP)"), "{r}");
        }
    }
}

async fn token_reads_routes(h: &Harness, token: &str) -> bool {
    h.request("GET", URI, Some(token), None).await.0 == 200
}

#[tokio::test]
async fn a_test_is_written_to_the_audit_log() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let (_, r) = h
        .request("POST", URI, Some(&t), Some(route("127.0.0.1:1")))
        .await;
    let test = format!("{URI}/{}/test", r["data"]["id"].as_str().unwrap());
    h.request("POST", &test, Some(&t), None).await;
    let (status, log) = h
        .request("GET", "/api/v1/audit?page_size=50", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{log}");
    assert!(log.to_string().contains("inbound_route.test"), "{log}");
}
