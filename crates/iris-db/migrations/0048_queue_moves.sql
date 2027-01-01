-- 0048_queue_moves — moving waiting mail to another group (spec 052).
-- Additive. A node with an earlier version cannot carry out a move: upgrade all nodes first.

ALTER TABLE node_commands DROP CONSTRAINT node_commands_kind_check;
ALTER TABLE node_commands ADD CONSTRAINT node_commands_kind_check CHECK (kind IN
    ('suspend_queue', 'resume_queue', 'bounce_queue', 'retry_queue', 'move_queue'));

-- One row per move. parts: what every node found, left and what arrived, by queue.
CREATE TABLE queue_moves (
    id          uuid PRIMARY KEY,
    source      text NOT NULL CHECK (source <> ''),
    target      text NOT NULL CHECK (target <> '' AND length(target) <= 255),
    reason      text NOT NULL DEFAULT '' CHECK (length(reason) <= 200),
    created_by  text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    state       text NOT NULL DEFAULT 'running'
                    CHECK (state IN ('running', 'done', 'incomplete', 'failed')),
    -- The queues it takes mail from; a second move of one of them waits.
    queues      text[] NOT NULL DEFAULT '{}',
    parts       jsonb NOT NULL DEFAULT '[]',
    finished_at timestamptz
);
CREATE INDEX queue_moves_created_idx ON queue_moves (created_at DESC);

-- Messages that arrived in another queue are counted by the note of their move.
CREATE INDEX mail_events_rebind_idx ON mail_events (occurred_at DESC)
    WHERE type = 'AdminRebind';
