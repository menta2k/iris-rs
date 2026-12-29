//! Spec 034 — the Valkey cluster: on Cluster Health and in Self Test.

use iris_core::valkey_state::{ValkeyMember, ValkeyState};

use crate::support::Harness;

fn member(address: &str, copy_of: Option<&str>) -> ValkeyMember {
    ValkeyMember {
        address: address.into(),
        copy_of: copy_of.map(Into::into),
        slots: if copy_of.is_none() { 5461 } else { 0 },
        up: true,
        follows: true,
    }
}

fn balanced() -> ValkeyState {
    ValkeyState {
        members: vec![
            member("a:1", None),
            member("a:2", Some("c:1")),
            member("b:1", None),
            member("b:2", Some("a:1")),
            member("c:1", None),
            member("c:2", Some("b:1")),
        ],
        problem: None,
    }
}

#[tokio::test]
async fn the_members_and_the_cluster() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let get = "/api/v1/cluster/valkey";
    let (status, body) = h.request("GET", get, None, None).await;
    assert_eq!(status.as_u16(), 401, "{body}");
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 0, "a single Valkey");
    assert!(body["state"].is_null());

    h.valkey.send_replace(balanced());
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    assert_eq!(body["state"]["level"], "ok");
    assert_eq!(body["data"][0]["role"], "main");
    assert_eq!(body["data"][0]["detail"], "holds 33% of the data");
    assert_eq!(body["data"][1]["copy_of"], "c:1");
    assert!(body["data"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["level"] == "ok"));

    // b was away: c has taken over.
    let mut crowded = balanced();
    crowded.members[2] = member("b:1", Some("c:2"));
    crowded.members[5] = member("c:2", None);
    h.valkey.send_replace(crowded.clone());
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    let state = &body["state"];
    assert_eq!(state["level"], "warning");
    assert!(
        state["advice"].as_str().unwrap().contains("about a minute"),
        "{state}"
    );

    crowded.members[2].copy_of = Some("a:1".into());
    h.valkey.send_replace(crowded.clone());
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    let advice = body["state"]["advice"].as_str().unwrap();
    assert!(advice.contains("cannot correct"), "{advice}");

    let mut behind = balanced();
    behind.members[1].follows = false;
    h.valkey.send_replace(behind);
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    assert_eq!(body["state"]["level"], "warning", "c:1 has no copy");
    for (i, level) in [(0, "ok"), (1, "warning"), (4, "warning")] {
        assert_eq!(body["data"][i]["level"], level);
    }

    crowded.members[2].up = false;
    h.valkey.send_replace(crowded.clone());
    let (_, body) = h.request("GET", get, Some(&t), None).await;
    assert!(body["state"]["advice"]
        .as_str()
        .unwrap()
        .contains("as soon as"));
    assert_eq!(body["data"][2]["level"], "warning", "does not answer");
    assert_eq!(body["data"][5]["level"], "warning", "has no copy");

    crowded.problem = Some("cluster_state is fail".into());
    h.valkey.send_replace(crowded);
    let (_, report) = h
        .request("POST", "/api/v1/tools/self-test", Some(&t), None)
        .await;
    let groups = report["data"]["groups"].as_array().unwrap();
    let group = groups.iter().find(|g| g["category"] == "services").unwrap();
    let results = group["results"].as_array().unwrap();
    let of = |label: &str| results.iter().find(|r| r["target_label"] == label).unwrap();
    assert_eq!(of("Valkey")["status"], "fail");
    assert_eq!(of("b:1")["status"], "warn");
    assert_eq!(of("a:1")["status"], "pass");
}
