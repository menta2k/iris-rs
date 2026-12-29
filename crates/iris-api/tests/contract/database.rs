//! Spec 032 — the primary database and its standby: for the dashboard and in Self Test.

use iris_core::database_state::{AutoSwitch, DatabaseServer, DatabaseState, ServerRole};

use crate::support::Harness;

fn server(address: &str, role: ServerRole, behind: Option<i64>) -> DatabaseServer {
    DatabaseServer {
        address: address.into(),
        role,
        behind_secs: behind,
        behind_bytes: behind.map(|_| 3 << 20),
    }
}

#[tokio::test]
async fn both_servers_and_what_to_do() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let get = "/api/v1/cluster/database";
    let (status, body) = h.request("GET", get, None, None).await;
    assert_eq!(status.as_u16(), 401, "{body}");
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 0, "one server");
    assert!(body["auto"].is_null());

    for (role, behind, level, advice) in [
        (ServerRole::Standby, Some(3), "ok", ""),
        (ServerRole::Standby, Some(61), "warning", "rejoin"),
        (ServerRole::Outdated, None, "warning", "rejoin"),
        (ServerRole::Unreachable, None, "warning", "standby"),
    ] {
        h.database.send_replace(DatabaseState {
            servers: vec![
                server("a:5432", ServerRole::Primary, None),
                server("b:5432", role, behind),
            ],
            problem: None,
            auto: None,
        });
        let (_, body) = h.request("GET", get, Some(&t), None).await;
        assert_eq!(body["data"][0]["level"], "ok");
        let b = &body["data"][1];
        assert_eq!(b["level"], level, "{b}");
        assert!(b["advice"].as_str().unwrap().contains(advice), "{b}");

        let (_, report) = h
            .request("POST", "/api/v1/tools/self-test", Some(&t), None)
            .await;
        let groups = report["data"]["groups"].as_array().unwrap();
        let group = groups.iter().find(|g| g["category"] == "services").unwrap();
        let results = group["results"].as_array().unwrap();
        let of_b = results.iter().find(|r| r["target_label"] == "b:5432");
        let expected = if level == "ok" { "pass" } else { "warn" };
        assert_eq!(of_b.unwrap()["status"], expected);
    }
}

#[tokio::test]
async fn whether_iris_can_switch_by_itself() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let moving = Some("b:5432".to_string());
    let gone = ServerRole::Unreachable;
    for (on, pending, third, level, detail) in [
        (true, None, ServerRole::Standby, "ok", "on: "),
        (true, None, gone, "warning", "only one standby"),
        (true, moving, gone, "warning", "moves to b:5432"),
        (false, None, gone, "ok", "off: "),
    ] {
        let behind = (third == ServerRole::Standby).then_some(0);
        h.database.send_replace(DatabaseState {
            servers: vec![
                server("a:5432", ServerRole::Primary, None),
                server("b:5432", ServerRole::Standby, Some(0)),
                server("c:5432", third, behind),
            ],
            problem: None,
            auto: Some(AutoSwitch {
                on,
                switches: 4,
                pending,
            }),
        });
        let (_, body) = h
            .request("GET", "/api/v1/cluster/database", Some(&t), None)
            .await;
        let auto = &body["auto"];
        assert_eq!(auto["level"], level, "{auto}");
        assert_eq!((&auto["on"], &auto["switches"]), (&on.into(), &4.into()));
        assert!(auto["detail"].as_str().unwrap().contains(detail), "{auto}");
        let c = body["data"][2]["detail"].as_str().unwrap();
        assert!(!c.contains("no standby"), "{c}");
        let (_, report) = h
            .request("POST", "/api/v1/tools/self-test", Some(&t), None)
            .await;
        assert!(report.to_string().contains("Automatic switch"));
    }
}
