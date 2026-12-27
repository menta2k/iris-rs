//! Ends key rotations (spec 018 US5): one node deletes the old private key from the
//! database, and every node its own copy.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_core::dkim_rotation::{DkimRotation, RotationState};
use iris_core::{ConfigStateRepository, DkimRotationRepository, DomainError, DomainResult};
use iris_policy::snapshot::dkim_key_path;

use crate::Job;

const EVERY: Duration = Duration::from_secs(600);

/// Where KumoMTA reads the old key, if there is one.
#[must_use]
pub fn old_key_path(rotation: &DkimRotation) -> Option<String> {
    let selector = rotation.old_selector.as_ref()?;
    Some(dkim_key_path(selector, &rotation.domain))
}

/// Deletes old keys that no mail needs any more.
pub struct RetireKeysJob {
    rotations: Arc<dyn DkimRotationRepository>,
    applied: Arc<dyn ConfigStateRepository>,
}

impl std::fmt::Debug for RetireKeysJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetireKeysJob").finish_non_exhaustive()
    }
}

impl RetireKeysJob {
    #[must_use]
    pub fn new(
        rotations: Arc<dyn DkimRotationRepository>,
        applied: Arc<dyn ConfigStateRepository>,
    ) -> Self {
        Self { rotations, applied }
    }
}

#[async_trait]
impl Job for RetireKeysJob {
    fn name(&self) -> String {
        "dkim-retire".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let old = |r: &DkimRotation| {
            r.state == RotationState::Switched && r.removable_at().is_some_and(|t| t <= Utc::now())
        };
        let due: Vec<_> = self
            .rotations
            .list()
            .await?
            .into_iter()
            .filter(old)
            .collect();
        if due.is_empty() {
            return Ok(());
        }
        let policy = self.applied.get().await?.content;
        for rotation in due {
            // The switch was never applied, so mail is still signed with the old key.
            if old_key_path(&rotation).is_some_and(|path| policy.contains(&path)) {
                continue;
            }
            self.rotations.retire(rotation.domain_id).await?;
            tracing::info!(domain = %rotation.domain, "deleted the old DKIM key");
        }
        Ok(())
    }
}

/// Deletes this node's copies of keys that were deleted from the database.
pub struct KeyFilesJob {
    rotations: Arc<dyn DkimRotationRepository>,
    policy_path: PathBuf,
}

impl std::fmt::Debug for KeyFilesJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyFilesJob").finish_non_exhaustive()
    }
}

impl KeyFilesJob {
    /// `policy_path`: the policy that this node's KumoMTA uses.
    #[must_use]
    pub fn new(rotations: Arc<dyn DkimRotationRepository>, policy_path: PathBuf) -> Self {
        Self {
            rotations,
            policy_path,
        }
    }
}

#[async_trait]
impl Job for KeyFilesJob {
    fn name(&self) -> String {
        "dkim-key-files".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let rotations = self.rotations.list().await?;
        let retired = rotations
            .iter()
            .filter(|r| r.state == RotationState::Retired)
            .filter_map(old_key_path);
        for path in retired {
            if !tokio::fs::try_exists(&path).await.unwrap_or(true) {
                continue;
            }
            // A node left out of the last deployments still signs with it.
            let policy = match tokio::fs::read_to_string(&self.policy_path).await {
                Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
                other => other.map_err(|e| {
                    DomainError::internal(format!("{}: {e}", self.policy_path.display()))
                })?,
            };
            if policy.contains(&path) {
                continue;
            }
            match tokio::fs::remove_file(&path).await {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    return Err(DomainError::internal(format!("{path}: {e}")))
                }
                _ => tracing::info!(path, "deleted an old DKIM key"),
            }
        }
        Ok(())
    }
}
