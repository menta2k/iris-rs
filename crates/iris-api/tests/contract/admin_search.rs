//! Spec 020 — admin list queries use paginated, permission-checked results.
use crate::support::Harness;
use serde_json::json;

#[tokio::test]
async fn admin_search_authority_and_metadata() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    let denied = h.token_with("dashboard:read").await;
    for resource in [
        "users",
        "audit",
        "worker-errors",
        "bounces",
        "dsn-messages",
        "feedback-reports",
        "dmarc/reports",
        "rspamd-results",
        "monitoring/probes",
    ] {
        let path = format!("/api/v1/{resource}");
        let query = format!("{path}?q=unmatched%25_&page=0&page_size=999");
        let (status, body) = h.request("GET", &query, Some(&denied), None).await;
        assert_eq!(status, 403, "{resource}: {body}");
        let (status, body) = h.request("GET", &path, Some(&owner), None).await;
        assert_eq!(status, 200, "{resource}: {body}");
        assert_eq!(body["meta"]["page"], 1);
        assert_eq!(body["meta"]["page_size"], 50);
        let (status, body) = h.request("GET", &query, Some(&owner), None).await;
        assert_eq!(status, 200, "{resource}: {body}");
        assert_eq!(
            body,
            json!({"data":[],"meta":{"total":0,"page":1,"page_size":200}}),
            "{resource}"
        );
    }
}

#[tokio::test]
async fn audit_details_are_safe_and_filtered_before_paging() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let owner = h.owner_token().await;
    h.exec(r#"INSERT INTO audit_entries (action,success,target_type,target_id,detail)
            SELECT 'changed', true,'mail','account%_'||i,
                   '{"enabled":true,"password":"do-not-return","nested":[{"api_key":"do-not-return"}]}'::jsonb
            FROM generate_series(1,12) AS i"#).await;
    let (status, body) = h
        .request(
            "GET",
            "/api/v1/audit?q=%20MAIL%3Aaccount%25_1%20&page_size=2&page=2",
            Some(&owner),
            None,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["meta"]["total"], 4);
    assert_eq!(body["data"].as_array().unwrap().len(), 2);
    assert_eq!(body["data"][0]["detail"]["enabled"], true);
    assert!(!body.to_string().contains("do-not-return"));
    let (_, body) = h
        .request("GET", "/api/v1/audit?q=do-not-return", Some(&owner), None)
        .await;
    assert_eq!(body["meta"]["total"], 0);
}
