//! T099 — retention planning emits SQL.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::entity::RetentionPolicy;
use iris_core::{DomainError, DomainResult, RetentionRepository};
use iris_workers::RetentionRunner;
use uuid::Uuid;

// ---- retention planning ----

struct FakeRetention {
    policies: Vec<RetentionPolicy>,
}
#[async_trait]
impl RetentionRepository for FakeRetention {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        Ok(self.policies.clone())
    }
    async fn upsert(&self, _: &str, _: i32, _: i32) -> DomainResult<RetentionPolicy> {
        Err(DomainError::internal("x"))
    }
}

#[tokio::test]
async fn retention_runner_plans_statements() {
    let repo = Arc::new(FakeRetention {
        policies: vec![RetentionPolicy {
            id: Uuid::new_v4(),
            table_name: "mail_records".into(),
            compress_after_days: 7,
            drop_after_days: 90,
        }],
    });
    let stmts = RetentionRunner::new(repo).plan().await.unwrap();
    assert_eq!(stmts.len(), 2);
    assert!(stmts[0].contains("add_compression_policy('mail_records', INTERVAL '7 days')"));
    assert!(stmts[1].contains("add_retention_policy('mail_records', INTERVAL '90 days')"));
}
