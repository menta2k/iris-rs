-- 0029_queue_management — queues of all nodes and what operators want of them (spec 014).
-- Additive. Nodes with an earlier version do not report and take no commands.

-- When a node reported last. seen_at stays if KumoMTA cannot be asked; error says why.
CREATE TABLE node_queue_state (
    node_id    text PRIMARY KEY CHECK (node_id <> ''),
    seen_at    timestamptz,
    tried_at   timestamptz NOT NULL,
    error      text
);

CREATE TABLE node_queues (
    node_id         text NOT NULL REFERENCES node_queue_state ON DELETE CASCADE,
    queue           text NOT NULL CHECK (queue <> ''),
    messages        bigint NOT NULL CHECK (messages >= 0),
    oldest_at       timestamptz,
    next_attempt_at timestamptz,
    suspended       boolean NOT NULL DEFAULT false,
    PRIMARY KEY (node_id, queue)
);
CREATE INDEX node_queues_queue_idx ON node_queues (queue);

-- One row per queue with mail every 5 minutes; the row with queue '' is the node's total
-- and shows that there was a report.
CREATE TABLE node_queue_history (
    node_id  text NOT NULL,
    queue    text NOT NULL,
    at       timestamptz NOT NULL,
    messages bigint NOT NULL,
    PRIMARY KEY (node_id, queue, at)
);
CREATE INDEX node_queue_history_at_idx ON node_queue_history (at);

-- What should be suspended. Every node compares its KumoMTA with this.
CREATE TABLE queue_suspensions (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    queue      text NOT NULL CHECK (queue <> ''),
    node_id    text NOT NULL DEFAULT '',          -- '': all nodes, also those added later
    except_nodes text[] NOT NULL DEFAULT '{}',    -- where it was resumed
    until      timestamptz,                       -- null: until resumed
    reason     text NOT NULL DEFAULT '' CHECK (length(reason) <= 200),
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (queue, node_id)
);

-- One-time work for one node.
CREATE TABLE node_commands (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    node_id     text NOT NULL,
    kind        text NOT NULL CHECK (kind IN
                    ('suspend_queue', 'resume_queue', 'bounce_queue', 'retry_queue')),
    argument    text NOT NULL,
    state       text NOT NULL DEFAULT 'pending'
                    CHECK (state IN ('pending', 'running', 'done', 'failed', 'expired')),
    result      text CHECK (length(result) <= 500),
    created_by  text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX node_commands_pending_idx ON node_commands (node_id, created_at)
    WHERE state = 'pending';

-- The last answers for a queue.
CREATE INDEX mail_events_failed_idx ON mail_events (queue, occurred_at DESC)
    WHERE type = 'TransientFailure';
