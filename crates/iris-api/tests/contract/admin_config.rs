//! Spec 020 configuration actions, including stale targets.
use crate::support::{limited_session, Harness};
use serde_json::json;

#[tokio::test]
async fn seed_keeps_custom_content_and_dkim_can_be_toggled() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    let reader = limited_session(&["dkim:read", "vmta:read"]);
    let blueprints = "/api/v1/blueprints";
    let seed = "/api/v1/blueprints/seed";
    let custom = json!({"name":"standard","content":{"custom":true}});
    assert_eq!(h.request("POST", blueprints, t, Some(custom)).await.0, 201);
    assert_eq!(h.request("POST", seed, Some(&reader), None).await.0, 403);
    for expected in [1, 0] {
        let (status, result) = h.request("POST", seed, t, None).await;
        assert_eq!(status, 200);
        assert_eq!(result["data"]["created"], expected);
    }
    let (_, items) = h.request("GET", blueprints, t, None).await;
    assert!(items["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["name"] == "standard" && r["content"]["custom"] == true));
    h.assert_audit(&owner, "blueprint.seed", true, &[]).await;

    h.exec("INSERT INTO dkim_domains (domain,private_key,public_key) VALUES ('example.org','private-placeholder','public-placeholder')").await;
    let (_, rows) = h.request("GET", "/api/v1/dkim-domains", t, None).await;
    let id = rows["data"][0]["id"].as_str().unwrap();
    let toggle = format!("/api/v1/dkim-domains/{id}/enabled");
    assert_eq!(
        h.request(
            "PATCH",
            &toggle,
            Some(&reader),
            Some(json!({"enabled":false}))
        )
        .await
        .0,
        403
    );
    for enabled in [false, true] {
        let (status, row) = h
            .request("PATCH", &toggle, t, Some(json!({"enabled":enabled})))
            .await;
        assert_eq!(status, 200);
        assert_eq!(row["data"], json!({"id":id,"enabled":enabled}));
        assert_eq!(
            h.request("GET", "/api/v1/dkim-domains", t, None).await.1["data"][0]["enabled"],
            enabled
        );
    }
    h.assert_audit(&owner, "dkim.update", true, &["private-placeholder"])
        .await;
}

#[tokio::test]
async fn config_deletes_are_audited_and_stale_targets_fail() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let t = Some(owner.as_str());
    let reader = limited_session(&["webhook:read", "settings:read"]);
    for (resource, action, body) in [
        (
            "inbound-routes",
            "inbound_route.delete",
            json!({"domain":"example.org","kind":"webhook","destination":"https://example.org/hook"}),
        ),
        (
            "subject-classifications",
            "subject_classification.delete",
            json!({"name":"test","pattern":"time","label":"t"}),
        ),
        (
            "event-processors",
            "event_processor.delete",
            json!({"name":"events"}),
        ),
    ] {
        let path = format!("/api/v1/{resource}");
        let (status, row) = h.request("POST", &path, t, Some(body)).await;
        assert_eq!(status, 201, "{row}");
        let target = format!("{path}/{}", row["data"]["id"].as_str().unwrap());
        let test = format!("{target}/test");
        if resource == "event-processors" {
            assert_eq!(h.request("POST", &test, Some(&reader), None).await.0, 403);
            let (status, reply) = h.request("POST", &test, t, None).await;
            assert_eq!(status, 409);
            assert!(reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("not connected"));
            h.assert_audit(&owner, "event_processor.test", false, &[])
                .await;
        }
        assert_eq!(
            h.request("DELETE", &target, Some(&reader), None).await.0,
            403
        );
        assert_eq!(h.request("DELETE", &target, t, None).await.0, 204);
        h.assert_audit(&owner, action, true, &[]).await;
        assert_eq!(h.request("DELETE", &target, t, None).await.0, 404);
        assert_eq!(h.request("GET", &path, t, None).await.1["data"], json!([]));
        if resource == "event-processors" {
            assert_eq!(h.request("POST", &test, t, None).await.0, 404);
        }
    }
}
