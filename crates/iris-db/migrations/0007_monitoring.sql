-- 0007_monitoring — US6: ESP/inbox placement monitoring. Mailbox accounts with
-- encrypted credentials, probes, and per-probe lifecycle events.

CREATE TABLE monitoring_accounts (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    provider   text NOT NULL,
    protocol   text NOT NULL DEFAULT 'imap',   -- imap | pop3
    host       text NOT NULL,
    port       integer NOT NULL DEFAULT 993,
    username   text NOT NULL,
    password   text NOT NULL,                   -- AES-GCM encrypted
    enabled    boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (provider, username)
);

CREATE TABLE monitoring_probes (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id  uuid NOT NULL REFERENCES monitoring_accounts(id) ON DELETE CASCADE,
    subject     text NOT NULL,
    token       text NOT NULL UNIQUE,
    status      text NOT NULL DEFAULT 'sent',    -- sent | fetched | expired
    placement   text,                            -- inbox | spam | missing
    raw_message text,
    sent_at     timestamptz NOT NULL DEFAULT now(),
    fetched_at  timestamptz
);
CREATE INDEX monitoring_probes_account_idx ON monitoring_probes (account_id, sent_at DESC);

CREATE TABLE monitoring_probe_events (
    occurred_at timestamptz NOT NULL DEFAULT now(),
    id          uuid NOT NULL DEFAULT gen_random_uuid(),
    probe_id    uuid NOT NULL,
    event       text NOT NULL,
    detail      jsonb NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (occurred_at, id)
);
CREATE INDEX monitoring_probe_events_probe_idx ON monitoring_probe_events (probe_id, occurred_at DESC);
