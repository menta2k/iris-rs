//! redb-backed openraft storage (task T009; research D1, `data-model.md` §A).
//!
//! Persists the Raft **log**, **vote**, **committed marker** and **snapshots** to
//! a per-node embedded redb file, plus the tiny replicated metadata state machine
//! (last-applied log, membership, applied-config epoch + checksum). It holds **no
//! secrets and no event data** — only cluster coordination metadata.
//!
//! The same cloneable [`RedbStore`] implements [`RaftLogStorage`],
//! [`RaftStateMachine`], [`RaftLogReader`] and [`RaftSnapshotBuilder`]; openraft
//! serialises all write IO, and reads come only from the (read-only) log reader
//! and snapshot builder, so sharing one `redb::Database` is safe.

use std::fmt;
use std::io::Cursor;
use std::ops::RangeBounds;
use std::path::Path;
use std::sync::Arc;

use openraft::storage::{
    LogFlushed, LogState, RaftLogReader, RaftLogStorage, RaftSnapshotBuilder, RaftStateMachine,
};
use openraft::{
    Entry, EntryPayload, LogId, RaftLogId, Snapshot, SnapshotMeta, StorageError, StorageIOError,
    StoredMembership, Vote,
};
use redb::{Database, ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};

use super::type_config::{ClusterRequest, ClusterResponse, RaftNode, RaftNodeId, TypeConfig};
use iris_core::DomainError;

/// Log entries: index → serialized [`Entry<TypeConfig>`].
const LOGS: TableDefinition<u64, &[u8]> = TableDefinition::new("raft_logs");
/// Single-row metadata blobs keyed by name (vote/committed/last_purged/sm/snapshot).
const META: TableDefinition<&str, &[u8]> = TableDefinition::new("raft_meta");

const K_VOTE: &str = "vote";
const K_COMMITTED: &str = "committed";
const K_LAST_PURGED: &str = "last_purged";
const K_SM: &str = "state_machine";
const K_SNAPSHOT: &str = "snapshot";

type NodeId = RaftNodeId;
type StorageResult<T> = Result<T, StorageError<NodeId>>;

/// The replicated metadata state machine (`data-model.md` §A: AppliedConfigMarker
/// plus openraft's required applied-log/membership pointers). Serialized into both
/// the `state_machine` meta row and snapshots.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateMachineData {
    /// Last log id applied to this state machine.
    pub last_applied_log: Option<LogId<NodeId>>,
    /// Last membership config applied (voters/learners).
    pub last_membership: StoredMembership<NodeId, RaftNode>,
    /// Last committed config epoch (== leader term at apply time).
    pub applied_config_epoch: u64,
    /// Deterministic policy checksum committed at that epoch (Principle V).
    pub applied_config_checksum: String,
    #[serde(default)]
    pub database: crate::switch::Decisions,
}

/// A stored snapshot: openraft metadata + the serialized [`StateMachineData`].
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSnapshot {
    meta: SnapshotMeta<NodeId, RaftNode>,
    data: Vec<u8>,
}

/// redb-backed Raft store. Cheaply cloneable (shares one `Arc<Database>`).
#[derive(Clone)]
pub struct RedbStore {
    db: Arc<Database>,
}

impl fmt::Debug for RedbStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RedbStore")
    }
}

impl RedbStore {
    /// Open (creating if needed) the embedded Raft store at `path`.
    ///
    /// # Errors
    /// Returns a dependency error if the directory or database cannot be created.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DomainError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                DomainError::dependency(format!("cluster store mkdir {parent:?}: {e}"))
            })?;
        }
        let db = Database::create(path)
            .map_err(|e| DomainError::dependency(format!("open cluster store {path:?}: {e}")))?;
        // Ensure tables exist so first reads don't fail.
        let wtx = db
            .begin_write()
            .map_err(|e| DomainError::dependency(format!("cluster store init txn: {e}")))?;
        {
            wtx.open_table(LOGS)
                .map_err(|e| DomainError::dependency(format!("cluster store init logs: {e}")))?;
            wtx.open_table(META)
                .map_err(|e| DomainError::dependency(format!("cluster store init meta: {e}")))?;
        }
        wtx.commit()
            .map_err(|e| DomainError::dependency(format!("cluster store init commit: {e}")))?;
        Ok(Self { db: Arc::new(db) })
    }

    fn get_meta(&self, key: &str) -> StorageResult<Option<Vec<u8>>> {
        let rtx = self.db.begin_read().map_err(io_read)?;
        let table = rtx.open_table(META).map_err(io_read)?;
        let got = table.get(key).map_err(io_read)?;
        Ok(got.map(|v| v.value().to_vec()))
    }

    fn put_meta(&self, key: &str, bytes: &[u8]) -> StorageResult<()> {
        let wtx = self.db.begin_write().map_err(io_write)?;
        {
            let mut table = wtx.open_table(META).map_err(io_write)?;
            table.insert(key, bytes).map_err(io_write)?;
        }
        wtx.commit().map_err(io_write)?;
        Ok(())
    }

    /// The decisions about the database (spec 033).
    ///
    /// # Errors
    /// Returns an error if the store cannot be read.
    pub fn decisions(&self) -> Result<crate::switch::Decisions, iris_core::DomainError> {
        let state = self.read_sm();
        state.map(|s| s.database).map_err(|e| {
            iris_core::DomainError::dependency(format!("the state of the cluster: {e}"))
        })
    }

    fn read_sm(&self) -> StorageResult<StateMachineData> {
        match self.get_meta(K_SM)? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| io_read_err(format!("decode state machine: {e}"))),
            None => Ok(StateMachineData::default()),
        }
    }

    fn write_sm(&self, sm: &StateMachineData) -> StorageResult<()> {
        let bytes = serde_json::to_vec(sm)
            .map_err(|e| io_write_err(format!("encode state machine: {e}")))?;
        self.put_meta(K_SM, &bytes)
    }
}

// Error helpers: wrap a redb / codec failure as an openraft StorageError.
fn io_read<E: std::error::Error + 'static>(e: E) -> StorageError<NodeId> {
    StorageIOError::read(&e).into()
}
fn io_write<E: std::error::Error + 'static>(e: E) -> StorageError<NodeId> {
    StorageIOError::write(&e).into()
}
fn io_read_err(msg: String) -> StorageError<NodeId> {
    StorageIOError::read(openraft::AnyError::error(msg)).into()
}
fn io_write_err(msg: String) -> StorageError<NodeId> {
    StorageIOError::write(openraft::AnyError::error(msg)).into()
}

impl RaftLogReader<TypeConfig> for RedbStore {
    async fn try_get_log_entries<
        RB: RangeBounds<u64> + Clone + std::fmt::Debug + openraft::OptionalSend,
    >(
        &mut self,
        range: RB,
    ) -> StorageResult<Vec<Entry<TypeConfig>>> {
        let rtx = self.db.begin_read().map_err(io_read)?;
        let table = rtx.open_table(LOGS).map_err(io_read)?;
        let mut out = Vec::new();
        for item in table.range(range).map_err(io_read)? {
            let (_, v) = item.map_err(io_read)?;
            let entry: Entry<TypeConfig> = serde_json::from_slice(v.value())
                .map_err(|e| io_read_err(format!("decode log entry: {e}")))?;
            out.push(entry);
        }
        Ok(out)
    }
}

impl RaftLogStorage<TypeConfig> for RedbStore {
    type LogReader = Self;

    async fn get_log_state(&mut self) -> StorageResult<LogState<TypeConfig>> {
        let last_purged: Option<LogId<NodeId>> = match self.get_meta(K_LAST_PURGED)? {
            Some(b) => serde_json::from_slice(&b)
                .map_err(|e| io_read_err(format!("decode last_purged: {e}")))?,
            None => None,
        };
        let rtx = self.db.begin_read().map_err(io_read)?;
        let table = rtx.open_table(LOGS).map_err(io_read)?;
        let last = table.last().map_err(io_read)?;
        let last_log_id = match last {
            Some((_, v)) => {
                let entry: Entry<TypeConfig> = serde_json::from_slice(v.value())
                    .map_err(|e| io_read_err(format!("decode last log entry: {e}")))?;
                Some(*entry.get_log_id())
            }
            None => last_purged,
        };
        Ok(LogState {
            last_purged_log_id: last_purged,
            last_log_id,
        })
    }

    async fn get_log_reader(&mut self) -> Self::LogReader {
        self.clone()
    }

    async fn save_vote(&mut self, vote: &Vote<NodeId>) -> StorageResult<()> {
        let bytes =
            serde_json::to_vec(vote).map_err(|e| io_write_err(format!("encode vote: {e}")))?;
        self.put_meta(K_VOTE, &bytes)
    }

    async fn read_vote(&mut self) -> StorageResult<Option<Vote<NodeId>>> {
        match self.get_meta(K_VOTE)? {
            Some(b) => Ok(Some(
                serde_json::from_slice(&b).map_err(|e| io_read_err(format!("decode vote: {e}")))?,
            )),
            None => Ok(None),
        }
    }

    async fn save_committed(&mut self, committed: Option<LogId<NodeId>>) -> StorageResult<()> {
        let bytes = serde_json::to_vec(&committed)
            .map_err(|e| io_write_err(format!("encode committed: {e}")))?;
        self.put_meta(K_COMMITTED, &bytes)
    }

    async fn read_committed(&mut self) -> StorageResult<Option<LogId<NodeId>>> {
        match self.get_meta(K_COMMITTED)? {
            Some(b) => Ok(serde_json::from_slice(&b)
                .map_err(|e| io_read_err(format!("decode committed: {e}")))?),
            None => Ok(None),
        }
    }

    async fn append<I>(&mut self, entries: I, callback: LogFlushed<TypeConfig>) -> StorageResult<()>
    where
        I: IntoIterator<Item = Entry<TypeConfig>> + openraft::OptionalSend,
        I::IntoIter: openraft::OptionalSend,
    {
        let wtx = self.db.begin_write().map_err(io_write)?;
        {
            let mut table = wtx.open_table(LOGS).map_err(io_write)?;
            for entry in entries {
                let bytes = serde_json::to_vec(&entry)
                    .map_err(|e| io_write_err(format!("encode log entry: {e}")))?;
                table
                    .insert(entry.get_log_id().index, bytes.as_slice())
                    .map_err(io_write)?;
            }
        }
        wtx.commit().map_err(io_write)?;
        // Durable after commit; report completion so Raft can advance.
        callback.log_io_completed(Ok(()));
        Ok(())
    }

    async fn truncate(&mut self, log_id: LogId<NodeId>) -> StorageResult<()> {
        let wtx = self.db.begin_write().map_err(io_write)?;
        {
            let mut table = wtx.open_table(LOGS).map_err(io_write)?;
            // Collect keys >= log_id.index, then remove (avoid borrow overlap).
            let keys: Vec<u64> = table
                .range(log_id.index..)
                .map_err(io_write)?
                .map(|r| r.map(|(k, _)| k.value()))
                .collect::<Result<_, _>>()
                .map_err(io_write)?;
            for k in keys {
                table.remove(k).map_err(io_write)?;
            }
        }
        wtx.commit().map_err(io_write)?;
        Ok(())
    }

    async fn purge(&mut self, log_id: LogId<NodeId>) -> StorageResult<()> {
        // Record the purge point first (the floor of the log).
        let bytes = serde_json::to_vec(&Some(log_id))
            .map_err(|e| io_write_err(format!("encode last_purged: {e}")))?;
        self.put_meta(K_LAST_PURGED, &bytes)?;
        let wtx = self.db.begin_write().map_err(io_write)?;
        {
            let mut table = wtx.open_table(LOGS).map_err(io_write)?;
            let keys: Vec<u64> = table
                .range(..=log_id.index)
                .map_err(io_write)?
                .map(|r| r.map(|(k, _)| k.value()))
                .collect::<Result<_, _>>()
                .map_err(io_write)?;
            for k in keys {
                table.remove(k).map_err(io_write)?;
            }
        }
        wtx.commit().map_err(io_write)?;
        Ok(())
    }
}

impl RaftSnapshotBuilder<TypeConfig> for RedbStore {
    async fn build_snapshot(&mut self) -> StorageResult<Snapshot<TypeConfig>> {
        let sm = self.read_sm()?;
        let data =
            serde_json::to_vec(&sm).map_err(|e| io_write_err(format!("encode snapshot: {e}")))?;
        let last_index = sm.last_applied_log.map_or(0, |id| id.index);
        let snapshot_id = format!("snap-{last_index}-epoch-{}", sm.applied_config_epoch);
        let meta = SnapshotMeta {
            last_log_id: sm.last_applied_log,
            last_membership: sm.last_membership.clone(),
            snapshot_id,
        };
        let stored = StoredSnapshot {
            meta: meta.clone(),
            data: data.clone(),
        };
        let bytes = serde_json::to_vec(&stored)
            .map_err(|e| io_write_err(format!("encode stored snapshot: {e}")))?;
        self.put_meta(K_SNAPSHOT, &bytes)?;
        Ok(Snapshot {
            meta,
            snapshot: Box::new(Cursor::new(data)),
        })
    }
}

impl RaftStateMachine<TypeConfig> for RedbStore {
    type SnapshotBuilder = Self;

    async fn applied_state(
        &mut self,
    ) -> StorageResult<(Option<LogId<NodeId>>, StoredMembership<NodeId, RaftNode>)> {
        let sm = self.read_sm()?;
        Ok((sm.last_applied_log, sm.last_membership))
    }

    async fn apply<I>(&mut self, entries: I) -> StorageResult<Vec<ClusterResponse>>
    where
        I: IntoIterator<Item = Entry<TypeConfig>> + openraft::OptionalSend,
        I::IntoIter: openraft::OptionalSend,
    {
        let mut sm = self.read_sm()?;
        let mut responses = Vec::new();
        for entry in entries {
            let log_id = *entry.get_log_id();
            sm.last_applied_log = Some(log_id);
            let mut refused = false;
            match entry.payload {
                EntryPayload::Blank => {}
                EntryPayload::Normal(ClusterRequest::SetAppliedConfig { epoch, checksum }) => {
                    // Monotonic: never move the recorded epoch backwards.
                    if epoch >= sm.applied_config_epoch {
                        sm.applied_config_epoch = epoch;
                        sm.applied_config_checksum = checksum;
                    }
                }
                EntryPayload::Normal(ClusterRequest::Database(change)) => {
                    refused = !sm.database.apply(&change);
                }
                EntryPayload::Membership(m) => {
                    sm.last_membership = StoredMembership::new(Some(log_id), m);
                }
            }
            responses.push(ClusterResponse {
                applied_epoch: sm.applied_config_epoch,
                refused,
            });
        }
        self.write_sm(&sm)?;
        Ok(responses)
    }

    async fn get_snapshot_builder(&mut self) -> Self::SnapshotBuilder {
        self.clone()
    }

    async fn begin_receiving_snapshot(&mut self) -> StorageResult<Box<Cursor<Vec<u8>>>> {
        Ok(Box::new(Cursor::new(Vec::new())))
    }

    async fn install_snapshot(
        &mut self,
        meta: &SnapshotMeta<NodeId, RaftNode>,
        snapshot: Box<Cursor<Vec<u8>>>,
    ) -> StorageResult<()> {
        let data = snapshot.into_inner();
        let sm: StateMachineData = serde_json::from_slice(&data)
            .map_err(|e| io_write_err(format!("decode installed snapshot: {e}")))?;
        self.write_sm(&sm)?;
        let stored = StoredSnapshot {
            meta: meta.clone(),
            data,
        };
        let bytes = serde_json::to_vec(&stored)
            .map_err(|e| io_write_err(format!("encode stored snapshot: {e}")))?;
        self.put_meta(K_SNAPSHOT, &bytes)
    }

    async fn get_current_snapshot(&mut self) -> StorageResult<Option<Snapshot<TypeConfig>>> {
        match self.get_meta(K_SNAPSHOT)? {
            Some(b) => {
                let stored: StoredSnapshot = serde_json::from_slice(&b)
                    .map_err(|e| io_read_err(format!("decode stored snapshot: {e}")))?;
                Ok(Some(Snapshot {
                    meta: stored.meta,
                    snapshot: Box::new(Cursor::new(stored.data)),
                }))
            }
            None => Ok(None),
        }
    }
}

/// Count entries currently present in the log (test/diagnostic helper).
impl RedbStore {
    /// Number of log entries currently stored.
    ///
    /// # Errors
    /// Returns a dependency error if the store cannot be read.
    pub fn log_len(&self) -> Result<u64, DomainError> {
        let rtx = self
            .db
            .begin_read()
            .map_err(|e| DomainError::dependency(format!("cluster store read txn: {e}")))?;
        let table = rtx
            .open_table(LOGS)
            .map_err(|e| DomainError::dependency(format!("cluster store open logs: {e}")))?;
        table
            .len()
            .map_err(|e| DomainError::dependency(format!("cluster store log len: {e}")))
    }
}
