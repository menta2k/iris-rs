-- 0010_cluster — cluster HA (spec 002-cluster-ha).
--
-- (1) Fencing epoch on the applied-config record. The config-apply path commits
--     only via a monotonic compare-and-set on this column under quorum-backed
--     leadership, so a deposed leader (older term) cannot apply (research D4;
--     data-model `config_state.epoch`). Default 0 preserves existing rows and
--     the single-node path (permanent-leader shim), which just increments it.
ALTER TABLE config_state ADD COLUMN IF NOT EXISTS epoch BIGINT NOT NULL DEFAULT 0;

-- (2) New permission cluster:read — view cluster health (leader/quorum/backlog).
--     Kept in sync with iris_core::builtin_role_permissions. owner has wildcard
--     already; grant the read to operator, security_admin and viewer.
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, 'cluster:read'
FROM roles r
WHERE r.name IN ('operator', 'security_admin', 'viewer')
ON CONFLICT DO NOTHING;

-- NOTE: the per-event-table unique `event_id` indexes for idempotent replay
-- (data-model "idempotency key") are added with the ingest-upsert work in
-- User Story 2 (task T027), not here.
