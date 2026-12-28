//! Names the API key in the audit entries of what is done with it (spec 025).

use std::cell::RefCell;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use iris_core::model::{Page, Search};
use iris_core::repo::{AuditRecord, AuditRepository, NewAuditEntry};
use iris_core::DomainResult;
use serde_json::{json, Value};
use uuid::Uuid;

/// In the details of an entry. Fields with "api_key" in their name are not shown.
const FIELD: &str = "via_key";

/// The key that a request came with.
#[derive(Debug, Clone)]
pub struct KeyRef {
    pub id: Uuid,
    pub name: String,
}

tokio::task_local! {
    static CURRENT: RefCell<Option<KeyRef>>;
}

/// Gives every request a place to note its key.
pub(crate) async fn scope(request: Request, next: Next) -> Response {
    CURRENT.scope(RefCell::new(None), next.run(request)).await
}

pub(crate) fn note(key: &KeyRef) {
    // Without the layer, as in tests of single extractors, there is nothing to note.
    let _ = CURRENT.try_with(|c| c.replace(Some(key.clone())));
}

fn current() -> Option<KeyRef> {
    CURRENT.try_with(|c| c.borrow().clone()).ok().flatten()
}

/// Starts a task that goes on without its request, and still knows the key.
pub(crate) fn spawn<F>(task: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(CURRENT.scope(RefCell::new(current()), task))
}

/// Wraps the audit log, so that no call can forget the key.
pub struct KeyAudit(pub Arc<dyn AuditRepository>);

impl std::fmt::Debug for KeyAudit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyAudit").finish_non_exhaustive()
    }
}

fn with_key(detail: Value, key: &KeyRef) -> Value {
    let key = json!({ "id": key.id, "name": key.name });
    match detail {
        Value::Object(fields) => {
            let own = std::iter::once((FIELD.to_string(), key));
            Value::Object(fields.into_iter().chain(own).collect())
        }
        Value::Null => json!({ FIELD: key }),
        other => json!({ "detail": other, FIELD: key }),
    }
}

#[async_trait]
impl AuditRepository for KeyAudit {
    async fn record(&self, entry: NewAuditEntry) -> DomainResult<()> {
        let entry = match current() {
            Some(key) => NewAuditEntry {
                detail: with_key(entry.detail, &key),
                ..entry
            },
            None => entry,
        };
        self.0.record(entry).await
    }

    async fn search(&self, search: Search) -> DomainResult<Page<AuditRecord>> {
        self.0.search(search).await
    }
}
