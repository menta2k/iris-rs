//! T117 — negative contract coverage: 401 (no session), 400 (bad body / bad
//! id), 404 (unknown id), 409 (duplicate) across representative endpoints.

use serde_json::json;

use crate::support::Harness;

#[tokio::test]
async fn unauthenticated_requests_are_rejected() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    // No token → 401 on an RBAC-gated endpoint.
    let (status, _) = h
        .request("GET", "/api/v1/monitoring/accounts", None, None)
        .await;
    assert_eq!(status, 401);
    let (status, _) = h
        .request("GET", "/api/v1/global-settings", None, None)
        .await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn malformed_ids_and_bodies_are_400() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // Not a UUID.
    let (status, _) = h
        .request(
            "DELETE",
            "/api/v1/inbound-routes/not-a-uuid",
            Some(&t),
            None,
        )
        .await;
    assert_eq!(status, 400);

    // Invalid enum value.
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inbound-routes",
            Some(&t),
            Some(json!({
                "domain": "x.example", "kind": "ftp"
            })),
        )
        .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn unknown_ids_are_404() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;
    let missing = "00000000-0000-0000-0000-000000000000";

    // Update a non-existent inbound route.
    let (status, _) = h
        .request(
            "PATCH",
            &format!("/api/v1/inbound-routes/{missing}"),
            Some(&t),
            Some(json!({
                "domain": "x.example", "kind": "maildir", "destination": "/var/mail/x"
            })),
        )
        .await;
    assert_eq!(status, 404);

    // Set password on a non-existent injection credential.
    let (status, _) = h
        .request(
            "PUT",
            &format!("/api/v1/injection-credentials/{missing}/password"),
            Some(&t),
            Some(json!({
                "password": "x"
            })),
        )
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn duplicate_unique_resource_is_409() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    // A maildir route requires an absolute-path destination (spec 004 US4 validation).
    let body =
        json!({ "domain": "dup.example.com", "kind": "maildir", "destination": "/var/mail/dup" });
    let (status, _) = h
        .request(
            "POST",
            "/api/v1/inbound-routes",
            Some(&t),
            Some(body.clone()),
        )
        .await;
    assert_eq!(status, 201);
    // Second insert on the UNIQUE(domain) constraint → 409.
    let (status, _) = h
        .request("POST", "/api/v1/inbound-routes", Some(&t), Some(body))
        .await;
    assert_eq!(status, 409);
}
