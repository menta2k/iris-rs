-- 0030_node_maintenance — nodes out of service, and configurations that go through the
-- cluster node by node (spec 017). Additive. Nodes with an earlier version ignore both.

ALTER TABLE cluster_nodes
    ADD COLUMN maintenance_since timestamptz,         -- set: in maintenance
    ADD COLUMN maintenance_by text,
    ADD COLUMN maintenance_reason text CHECK (length(maintenance_reason) <= 200),
    ADD COLUMN maintenance_refuses_since timestamptz, -- set by the node: its policy refuses mail
    -- What the node uses, as in config_state. A node that must wait with a new
    -- configuration keeps rendering this one.
    ADD COLUMN adopted_snapshot jsonb,
    ADD COLUMN adopted_format integer;

-- All messages in KumoMTA, also those that are being sent right now.
ALTER TABLE node_queue_state ADD COLUMN messages bigint CHECK (messages >= 0);

CREATE TABLE deployments (
    id               bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    version          bigint NOT NULL,                  -- not a foreign key: outlives pruning
    previous_version bigint,
    revision         text NOT NULL,
    state            text NOT NULL DEFAULT 'running'
                         CHECK (state IN ('running', 'stopped', 'done', 'cancelled')),
    soak_secs        integer NOT NULL CHECK (soak_secs BETWEEN 15 AND 3600),
    reason           text CHECK (length(reason) <= 500),
    created_by       text NOT NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz
);
-- At most one that is not finished.
CREATE UNIQUE INDEX deployments_unfinished_idx ON deployments ((true))
    WHERE state IN ('running', 'stopped');

CREATE TABLE deployment_nodes (
    deployment_id bigint NOT NULL REFERENCES deployments ON DELETE CASCADE,
    node_id       text NOT NULL,
    position      integer NOT NULL,
    state         text NOT NULL DEFAULT 'waiting'
                      CHECK (state IN ('waiting', 'installing', 'checking', 'done', 'failed',
                                       'skipped', 'excluded')),
    started_at    timestamptz,
    installed_at  timestamptz,
    healthy_since timestamptz,                         -- KumoMTA's first answer after that
    checked_at    timestamptz,                         -- its last
    finished_at   timestamptz,
    error         text CHECK (length(error) <= 500),
    PRIMARY KEY (deployment_id, node_id),
    UNIQUE (deployment_id, position)
);

-- The deployment the published configuration came with; null: all nodes at once.
ALTER TABLE config_state ADD COLUMN deployment_id bigint;
