-- 0023_runtime_reliability — spec 009. Additive only: nodes still running the
-- previous version keep working during a rolling upgrade.

-- Addresses whose Redis suppression key may differ from suppression_entries.
-- It records "this address is dirty", not an operation, so replaying or
-- reordering is harmless. A marker is cleared only if its version is unchanged.
CREATE SEQUENCE suppression_cache_sync_version_seq;
CREATE TABLE suppression_cache_sync (
    address   text PRIMARY KEY,
    version   bigint NOT NULL DEFAULT nextval('suppression_cache_sync_version_seq'),
    marked_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX suppression_cache_sync_order_idx ON suppression_cache_sync (marked_at);

-- Suppressions are matched without regard to letter case when synchronising.
CREATE INDEX suppression_cache_sync_lower_idx ON suppression_cache_sync (lower(address));
CREATE INDEX suppression_address_lower_idx ON suppression_entries (lower(address));

-- Progress of importing suppressions that earlier versions kept only in Redis.
-- The second pass catches entries written by old nodes during a rolling upgrade.
CREATE TABLE suppression_import (
    id           integer PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    completed_at timestamptz,
    repeated_at  timestamptz
);
INSERT INTO suppression_import (id) VALUES (1) ON CONFLICT DO NOTHING;

-- Consecutive soft failures per address since its last delivery.
CREATE TABLE soft_bounce_counters (
    address text PRIMARY KEY,
    count   integer NOT NULL DEFAULT 1 CHECK (count >= 1),
    last_at timestamptz NOT NULL DEFAULT now()
);

-- Stream entry a DSN came from, so a redelivered entry is recorded once.
ALTER TABLE dsn_messages ADD COLUMN stream_id text;
CREATE INDEX dsn_stream_id_idx ON dsn_messages (stream_id) WHERE stream_id IS NOT NULL;

-- Whether an event is new, for use in the WHERE clause of its insert. Two nodes
-- may receive one event at the same time, and a hypertable cannot have a unique
-- index without its time column. The lock is held until the transaction ends, so
-- the second node waits. VOLATILE matters: each statement in the body then sees
-- what was committed while it waited, unlike the calling INSERT.
CREATE OR REPLACE FUNCTION mail_record_is_new(event_id text) RETURNS boolean
LANGUAGE plpgsql VOLATILE AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended(concat_ws(':', current_schema(), 'mail', event_id), 0));
    RETURN NOT EXISTS (SELECT 1 FROM mail_records WHERE kumo_id = event_id);
END $$;

-- The same for a DSN. One without a stream id cannot be recognised again.
CREATE OR REPLACE FUNCTION dsn_message_is_new(event_id text) RETURNS boolean
LANGUAGE plpgsql VOLATILE AS $$
BEGIN
    IF event_id IS NULL THEN
        RETURN true;
    END IF;
    PERFORM pg_advisory_xact_lock(hashtextextended(concat_ws(':', current_schema(), 'dsn', event_id), 0));
    RETURN NOT EXISTS (SELECT 1 FROM dsn_messages WHERE stream_id = event_id);
END $$;

-- Per-node health of background workers.
CREATE TABLE worker_status (
    node_id         text NOT NULL,
    worker          text NOT NULL,
    state           text NOT NULL CHECK (state IN ('starting', 'running', 'waiting', 'stopped')),
    heartbeat_at    timestamptz NOT NULL,
    last_success_at timestamptz,
    restarts        bigint NOT NULL DEFAULT 0 CHECK (restarts >= 0),
    last_error      text CHECK (char_length(last_error) <= 500),
    started_at      timestamptz NOT NULL,
    PRIMARY KEY (node_id, worker)
);
