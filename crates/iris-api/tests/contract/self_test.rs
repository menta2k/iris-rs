//! Spec 006 (T021): contract test for POST /tools/self-test over the real router + DB.
//!
//! With no VMTAs/DKIM/listeners/TLS policies configured, the sweep enumerates zero targets and
//! does NO network I/O, so the result is deterministic: a report whose groups for the
//! configuration each report "nothing to check". This exercises the envelope and the empty-config path
//! without depending on live DNS.

use crate::support::Harness;

#[tokio::test]
async fn self_test_empty_config_has_nothing_to_check() {
    let Some(h) = Harness::setup().await else {
        return;
    };
    let t = h.owner_token().await;

    let (status, body) = h
        .request("POST", "/api/v1/tools/self-test", Some(&t), None)
        .await;
    assert_eq!(status, 200, "{body}");

    let data = &body["data"];
    // Only the node itself is looked at, which has not reported in this test.
    assert_eq!(data["verdict"], "warnings");
    assert!(data["generated_at"].is_string());
    assert!(data["duration_ms"].is_number());

    let groups = data["groups"].as_array().expect("groups array");
    assert_eq!(
        groups.len(),
        7,
        "one group per category (services, dns, dkim, spf, dmarc, tls, routing)"
    );
    let (services, others): (Vec<_>, Vec<_>) =
        groups.iter().partition(|g| g["category"] == "services");
    assert_eq!(services[0]["results"][0]["status"], "unknown");
    for g in others {
        assert!(
            g["results"].as_array().unwrap().is_empty(),
            "no targets configured → no results"
        );
        assert_eq!(
            g["empty_reason"], "nothing to check",
            "empty category must explain itself"
        );
    }

    // Counts are all zero on an empty sweep.
    let counts = &data["counts"];
    assert_eq!(counts["pass"], 0);
    assert_eq!(counts["fail"], 0);
}
