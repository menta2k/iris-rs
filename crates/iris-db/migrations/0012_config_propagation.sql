-- 0012_config_propagation — cluster-wide configuration propagation (spec 003).
--
-- (1) config_state becomes the shared desired-state source of truth that every
--     node reconciles from (research D1). `snapshot` holds the serialized shared
--     ConfigSnapshot (no node identity, no secret material); `policy_format` is
--     the minimum renderer/template version required to render it (research D3).
--     `epoch` already exists (0010) and is the propagation cursor + fencing token.
ALTER TABLE config_state ADD COLUMN IF NOT EXISTS snapshot jsonb NOT NULL DEFAULT '{}';
ALTER TABLE config_state ADD COLUMN IF NOT EXISTS policy_format int NOT NULL DEFAULT 1
    CHECK (policy_format >= 1);

-- (2) cluster_nodes — the node registry (plane ②, research D5). A node self-
--     declares its identity in local config and proposes it to the leader, which
--     validates (egress-IP ownership is globally unique) and persists it here;
--     the registry is shared state so other nodes render node-relative egress and
--     the Cluster Health page can show per-node convergence. Facts are written via
--     leader-validated registration; adopted_epoch/checksum/status are written by
--     the node itself as its reconcile result.
CREATE TABLE IF NOT EXISTS cluster_nodes (
    node_id                 text PRIMARY KEY CHECK (node_id <> ''),
    status                  text NOT NULL DEFAULT 'catching_up'
                              CHECK (status IN ('active','catching_up','conflict','down')),
    listeners               jsonb NOT NULL DEFAULT '[]',
    hostname                text NOT NULL DEFAULT '',
    spool_paths             jsonb NOT NULL DEFAULT '{}',
    owned_egress_ips        jsonb NOT NULL DEFAULT '[]',
    proxy_endpoint          text,
    adopted_epoch           bigint NOT NULL DEFAULT 0 CHECK (adopted_epoch >= 0),
    adopted_checksum        text NOT NULL DEFAULT '',
    policy_format_supported int NOT NULL DEFAULT 1 CHECK (policy_format_supported >= 1),
    last_seen               timestamptz NOT NULL DEFAULT now()
);

-- Global uniqueness of egress-IP ownership across active nodes is enforced in the
-- leader-side registration validation (application level, over the flattened
-- owned_egress_ips arrays); a DB exclusion constraint over jsonb arrays is not
-- expressible portably, so the invariant lives in PgNodeRegistryRepository.

-- (3) New permission cluster:write — register node identity / write coordination
--     state. owner has the wildcard; operator gets it (nodes run under an operator-
--     class service identity). Kept in sync with iris_core::builtin_role_permissions.
INSERT INTO role_permissions (role_id, permission)
SELECT r.id, 'cluster:write'
FROM roles r
WHERE r.name IN ('operator')
ON CONFLICT DO NOTHING;
