-- 0013_rollout_status — add the 'restarting' node status (spec 003 US6, T044).
--
-- Rolling-restart coordination (FR-022/023, research D8) marks a node 'restarting'
-- for the duration of a restart-class install so at most one node restarts at a
-- time. A forward-only CHECK relaxation (0012 stays byte-stable so its checksum
-- never shifts under already-migrated databases).

ALTER TABLE cluster_nodes
    DROP CONSTRAINT IF EXISTS cluster_nodes_status_check;

ALTER TABLE cluster_nodes
    ADD CONSTRAINT cluster_nodes_status_check
    CHECK (status IN ('active', 'catching_up', 'conflict', 'down', 'restarting'));
