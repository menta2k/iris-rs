//! Spec 011 US1: only the configuration that was reviewed is applied.

mod support;

use std::sync::Arc;

use iris_core::{CatalogDkim, ConfigCatalog, ErrorKind};
use iris_policy::{ApplyRequest, PolicyService};
use support::{listener, vmta, FakeAudit, FakeCatalog, FakeState, RecordingMta};

struct Setup {
    catalog: Arc<FakeCatalog>,
    state: Arc<FakeState>,
    audit: Arc<FakeAudit>,
    mta: Arc<RecordingMta>,
    service: PolicyService,
}

fn setup() -> Setup {
    let catalog = Arc::new(FakeCatalog::with(ConfigCatalog {
        listeners: vec![listener("submission", None)],
        vmtas: vec![vmta("a", "10.0.0.1")],
        ..Default::default()
    }));
    let (state, audit, mta): (Arc<FakeState>, Arc<FakeAudit>, Arc<RecordingMta>) =
        Default::default();
    let service = PolicyService::new(catalog.clone(), state.clone(), audit.clone(), mta.clone());
    Setup {
        catalog,
        state,
        audit,
        mta,
        service,
    }
}

impl Setup {
    async fn reviewed(&self) -> ApplyRequest {
        let preview = self
            .service
            .preview(&[], &Default::default())
            .await
            .unwrap();
        ApplyRequest {
            expected_revision: Some(preview.revision.0),
            ..ApplyRequest::by("op@example.com")
        }
    }
}

#[tokio::test]
async fn what_was_reviewed_is_applied() {
    let s = setup();
    let request = ApplyRequest {
        note: Some("  first  ".into()),
        ..s.reviewed().await
    };
    s.service.apply(&request).await.unwrap();
    assert_eq!(*s.mta.installs.lock().unwrap(), 1);
    let saved = s.state.saved.lock().unwrap();
    assert_eq!(saved[0].note.as_deref(), Some("first"));
    assert_eq!(
        Some(&saved[0].revision.0),
        request.expected_revision.as_ref()
    );
}

#[tokio::test]
async fn any_change_since_the_review_is_refused() {
    type Edit = fn(&mut ConfigCatalog);
    let edits: [(&str, Edit); 5] = [
        ("an address", |c| c.vmtas[0].ip_address = "10.0.0.2".into()),
        // These do not show in the shared policy, only in that of single nodes.
        ("a listener's node", |c| {
            c.listeners[0].node_id = Some("n1".into())
        }),
        ("a VMTA's owner", |c| {
            c.vmtas[0].owner_node = Some("n1".into())
        }),
        ("a signer", |c| {
            c.dkim.push(CatalogDkim {
                domain: "example.com".into(),
                selector: "s".into(),
                enabled: true,
            });
        }),
        ("a removal", |c| c.vmtas.clear()),
    ];
    for (what, edit) in edits {
        let s = setup();
        let request = s.reviewed().await;
        s.catalog.change(edit);
        let current = s.service.pending().await.unwrap().revision.0;
        for clustered in [false, true] {
            let error = if clustered {
                s.service.publish(&request, 1).await.unwrap_err()
            } else {
                s.service.apply(&request).await.unwrap_err()
            };
            assert_eq!(error.code, "REVISION_CHANGED", "{what}");
            assert_eq!(error.kind(), ErrorKind::Conflict);
            assert_eq!(error.details.unwrap()["current_revision"], current);
        }
        assert_eq!(*s.mta.installs.lock().unwrap(), 0, "{what}");
        assert!(s.state.saved.lock().unwrap().is_empty(), "{what}");
        let audited = s.audit.0.lock().unwrap();
        assert_eq!(audited.len(), 2, "refusals are audited");
        assert!(audited.iter().all(|a| !a.success));
    }
}

#[tokio::test]
async fn without_a_revision_it_works_as_before_and_is_marked() {
    let s = setup();
    s.service
        .apply(&ApplyRequest::by("script@example.com"))
        .await
        .unwrap();
    assert_eq!(*s.mta.installs.lock().unwrap(), 1);
    assert!(s.audit.0.lock().unwrap()[0].detail["warning"].is_string());
    s.service.apply(&s.reviewed().await).await.unwrap();
    assert!(s.audit.0.lock().unwrap()[1].detail["warning"].is_null());
}

#[tokio::test]
async fn too_long_notes_are_refused_before_anything_happens() {
    let s = setup();
    for (chars, accepted) in [(500, true), (501, false)] {
        let request = ApplyRequest {
            note: Some("ё".repeat(chars)),
            ..s.reviewed().await
        };
        assert_eq!(s.service.apply(&request).await.is_ok(), accepted);
    }
    assert_eq!(*s.mta.installs.lock().unwrap(), 1);
}

#[tokio::test]
async fn the_preview_says_what_would_change() {
    let s = setup();
    let first = s.service.preview(&[], &Default::default()).await.unwrap();
    assert!(first.active_version.is_none() && first.changes.is_empty() && first.restart_required);
    s.service.apply(&s.reviewed().await).await.unwrap();
    let applied = s.service.preview(&[], &Default::default()).await.unwrap();
    assert!(applied.changes.is_empty() && !applied.restart_required);

    s.catalog
        .change(|c| c.vmtas[0].ip_address = "10.0.0.2".into());
    let changed = s.service.preview(&[], &Default::default()).await.unwrap();
    assert_eq!(changed.changes.len(), 1);
    assert_eq!(changed.changes[0].fields[0].field, "ip_address");
    assert!(!changed.restart_required, "a reload is enough");
}
