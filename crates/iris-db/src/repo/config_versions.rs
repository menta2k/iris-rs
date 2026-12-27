//! The active configuration (`config_state`) and its history (spec 011).

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{
    AppliedConfig, AppliedVersion, ApplyLock, ConfigHistoryRepository, ConfigStateRepository,
    ConfigVersion, ConfigVersionInfo, DomainError, DomainResult, Page, Pagination, Revision,
    SavedVersion, VersionId, KEPT_VERSIONS,
};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use tokio::sync::Mutex;

use super::{deployment, map_sqlx};

/// Any number, but the same on every node.
const APPLY_LOCK_KEY: i32 = 0x6972_0011;

/// `config_state` and `config_versions` persistence.
#[derive(Debug, Clone)]
pub struct PgConfigStateRepository {
    pool: PgPool,
    /// Taken before the database lock, so that at most one connection waits for that.
    local: Arc<Mutex<()>>,
}

impl PgConfigStateRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            local: Arc::default(),
        }
    }
}

const INFO: &str = "v.version, v.created_at, v.author, v.note, v.summary, v.restored_from,
    v.version IS NOT DISTINCT FROM (SELECT s.version FROM config_state s WHERE s.id = 1) AS active";

fn info(r: &PgRow) -> ConfigVersionInfo {
    ConfigVersionInfo {
        version: VersionId(r.get("version")),
        created_at: r.get("created_at"),
        author: r.get("author"),
        note: r.get("note"),
        summary: r.get("summary"),
        restored_from: r.get::<Option<i64>, _>("restored_from").map(VersionId),
        active: r.get("active"),
    }
}

fn version(r: &PgRow) -> ConfigVersion {
    ConfigVersion {
        info: info(r),
        revision: Revision(r.get("revision")),
        content: r.get("content"),
        policy_format: r.get("policy_format"),
        epoch: r.get("epoch"),
        snapshot: r.get("snapshot"),
    }
}

/// Makes `a` the active configuration, unless a newer leader did so already.
async fn activate(tx: &mut PgConnection, a: &AppliedVersion) -> DomainResult<()> {
    let (snapshot, epoch) = match &a.published {
        Some((snapshot, epoch)) => (Some(snapshot), Some(*epoch)),
        None => (None, None),
    };
    let done = sqlx::query(
        "UPDATE config_state
         SET content = $1, checksum = $2, init_checksum = $3, policy_format = $4,
             snapshot = coalesce($5::jsonb, snapshot), epoch = coalesce($6, epoch),
             applied_at = now(), applied_by = $7
         WHERE id = 1 AND epoch <= coalesce($6, epoch)",
    )
    .bind(&a.content)
    .bind(&a.checksum)
    .bind(&a.init_checksum)
    .bind(a.policy_format)
    .bind(snapshot)
    .bind(epoch)
    .bind(&a.author)
    .execute(tx)
    .await
    .map_err(map_sqlx)?;
    if done.rows_affected() == 0 {
        return Err(DomainError::conflict(
            "a newer cluster leader took over; apply the configuration there",
        ));
    }
    Ok(())
}

async fn insert_version(
    tx: &mut PgConnection,
    a: &AppliedVersion,
    restored_from: Option<i64>,
) -> DomainResult<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO config_versions
             (author, note, revision, init_checksum, snapshot, content, policy_format, epoch,
              restored_from, summary)
         SELECT $1, $2, $3, $4, $5, $6, $7, epoch, $8, $9 FROM config_state WHERE id = 1
         RETURNING version",
    )
    .bind(&a.author)
    .bind(&a.note)
    .bind(&a.revision.0)
    .bind(&a.init_checksum)
    .bind(&a.stored_snapshot)
    .bind(&a.stored_content)
    .bind(a.policy_format)
    .bind(restored_from)
    .bind(&a.summary)
    .fetch_one(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    sqlx::query("UPDATE config_state SET version = $1 WHERE id = 1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
    sqlx::query(
        "DELETE FROM config_versions WHERE version <> $1 AND version NOT IN
             (SELECT version FROM config_versions ORDER BY version DESC LIMIT $2)",
    )
    .bind(id)
    .bind(KEPT_VERSIONS)
    .execute(tx)
    .await
    .map_err(map_sqlx)?;
    Ok(id)
}

#[async_trait]
impl ConfigStateRepository for PgConfigStateRepository {
    async fn get(&self) -> DomainResult<AppliedConfig> {
        let r = sqlx::query(
            "SELECT content, checksum, init_checksum, snapshot::text AS snapshot,
                    epoch, policy_format, applied_at, applied_by, deployment_id
             FROM config_state WHERE id = 1",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(AppliedConfig {
            content: r.get("content"),
            checksum: r.get("checksum"),
            init_checksum: r.get("init_checksum"),
            snapshot: r.get("snapshot"),
            epoch: r.get("epoch"),
            policy_format: r.get("policy_format"),
            applied_at: r.get("applied_at"),
            applied_by: r.get("applied_by"),
            deployment: r.get("deployment_id"),
        })
    }
}

#[async_trait]
impl ConfigHistoryRepository for PgConfigStateRepository {
    async fn lock(&self) -> DomainResult<ApplyLock> {
        let local = self.local.clone().lock_owned().await;
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        sqlx::query("SET LOCAL lock_timeout = '60s'")
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        // Tests share a database, but not a schema.
        sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext(current_schema()))")
            .bind(APPLY_LOCK_KEY)
            .execute(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(db) if db.code().as_deref() == Some("55P03") => {
                    DomainError::conflict("another apply or restore is still running; try again")
                }
                _ => map_sqlx(e),
            })?;
        // Dropping the transaction ends it, which releases the lock.
        Ok(Box::new((tx, local)))
    }

    async fn save(&self, a: &AppliedVersion) -> DomainResult<SavedVersion> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        deployment::refuse_if_active(&mut tx).await?;
        activate(&mut tx, a).await?;
        let active = sqlx::query(
            "SELECT v.version, v.revision FROM config_versions v
             JOIN config_state s ON s.version = v.version WHERE s.id = 1",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let restored =
            sqlx::query("DELETE FROM config_restore_pending RETURNING from_version, revision")
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        let previous: Option<i64> = active.as_ref().map(|r| r.get("version"));
        let saved = match active {
            Some(r) if r.get::<String, _>("revision") == a.revision.0 => SavedVersion {
                version: VersionId(r.get("version")),
                created: false,
                deployment: None,
            },
            _ => {
                let from = restored
                    .filter(|r| r.get::<String, _>("revision") == a.revision.0)
                    .map(|r| r.get("from_version"));
                SavedVersion {
                    version: VersionId(insert_version(&mut tx, a, from).await?),
                    created: true,
                    deployment: None,
                }
            }
        };
        let deployment = deployment::start(&mut tx, a, (saved.version.0, previous)).await?;
        let saved = SavedVersion {
            deployment,
            ..saved
        };
        tx.commit().await.map_err(map_sqlx)?;
        Ok(saved)
    }

    async fn versions(&self, page: Pagination) -> DomainResult<Page<ConfigVersionInfo>> {
        let p = page.clamped();
        let total: i64 = sqlx::query_scalar("SELECT count(*) FROM config_versions")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        let rows = sqlx::query(&format!(
            "SELECT {INFO} FROM config_versions v ORDER BY v.version DESC LIMIT $1 OFFSET $2"
        ))
        .bind(i64::try_from(p.limit()).unwrap_or(i64::MAX))
        .bind(i64::try_from(p.offset()).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(Page {
            items: rows.iter().map(info).collect(),
            total: u64::try_from(total).unwrap_or_default(),
            page: p.page,
            page_size: p.page_size,
        })
    }

    async fn version(&self, id: VersionId) -> DomainResult<ConfigVersion> {
        sqlx::query(&format!(
            "SELECT v.*, {INFO} FROM config_versions v WHERE v.version = $1"
        ))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .as_ref()
        .map(version)
        .ok_or_else(|| DomainError::not_found(format!("there is no version {id}")))
    }

    async fn active_version(&self) -> DomainResult<Option<ConfigVersion>> {
        let row = sqlx::query(&format!(
            "SELECT v.*, {INFO} FROM config_versions v
             WHERE v.version = (SELECT version FROM config_state WHERE id = 1)"
        ))
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row.as_ref().map(version))
    }
}
