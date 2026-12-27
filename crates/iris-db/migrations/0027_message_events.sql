-- 0027_message_events — what happened to a message besides its result (spec 012).
-- Additive: nodes still running the previous version keep working.

CREATE TABLE mail_events (
    occurred_at   timestamptz NOT NULL,
    event_key     text NOT NULL,
    kumo_id       text NOT NULL,
    type          text NOT NULL CHECK (type IN ('Reception', 'TransientFailure', 'Delayed',
                      'AdminRebind', 'DeferredInjectionRebind', 'XferOut', 'XferIn')),
    sender        text,
    recipient     text,
    domain        text,
    egress_source text,
    peer          text,
    response      text,
    queue         text,
    node          text,
    attempt       integer NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    size_bytes    bigint
);
SELECT create_hypertable('mail_events', 'occurred_at', if_not_exists => TRUE,
                         create_default_indexes => FALSE);

-- An event that arrives again is the same record, so it has the same key and time.
CREATE UNIQUE INDEX mail_events_key_idx ON mail_events (event_key, occurred_at);
CREATE INDEX mail_events_message_idx ON mail_events (kumo_id, occurred_at);
CREATE INDEX mail_events_recipient_idx ON mail_events (lower(recipient), occurred_at DESC);
CREATE INDEX mail_events_sender_idx ON mail_events (lower(sender), occurred_at DESC);

ALTER TABLE mail_records
    ADD COLUMN attempt integer,
    ADD COLUMN peer    text,
    ADD COLUMN queue   text,
    ADD COLUMN node    text;
CREATE INDEX mail_records_recipient_search_idx
    ON mail_records (lower(recipient), occurred_at DESC);
CREATE INDEX mail_records_sender_search_idx ON mail_records (lower(sender), occurred_at DESC);

-- Set only when a signed return address proves which message it is about.
ALTER TABLE dsn_messages ADD COLUMN message_id text;
CREATE INDEX dsn_messages_message_idx ON dsn_messages (message_id) WHERE message_id IS NOT NULL;
ALTER TABLE feedback_reports ADD COLUMN message_id text;
CREATE INDEX feedback_reports_message_idx
    ON feedback_reports (message_id) WHERE message_id IS NOT NULL;

ALTER TABLE global_settings
    ADD COLUMN record_message_events boolean NOT NULL DEFAULT false;

INSERT INTO retention_policies (table_name, compress_after_days, drop_after_days)
VALUES ('mail_events', 2, 30) ON CONFLICT (table_name) DO NOTHING;
