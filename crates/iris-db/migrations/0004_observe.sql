-- 0004_observe — US3 mail observation: the mail_records hypertable (ingested
-- KumoMTA logs), a continuous aggregate for dashboard volume, and bounce_records.
-- worker_error_logs already exists (0001_core).

CREATE TABLE mail_records (
    occurred_at    timestamptz NOT NULL DEFAULT now(),
    id             uuid NOT NULL DEFAULT gen_random_uuid(),
    kumo_id        text NOT NULL,
    type           text NOT NULL,
    recipient      text,
    sender         text,
    from_header    text,
    domain         text,
    mailclass      text,
    classification text,
    egress_source  text,
    diagnostic     text,
    response       text,
    next_attempt   timestamptz,
    PRIMARY KEY (occurred_at, id)
);
SELECT create_hypertable('mail_records', 'occurred_at', if_not_exists => TRUE);

-- Dedupe key: KumoMTA record id is unique across the retention window. The
-- unique index includes the partitioning column (required by TimescaleDB).
CREATE UNIQUE INDEX mail_records_kumo_id_idx ON mail_records (kumo_id, occurred_at);
CREATE INDEX mail_records_domain_idx ON mail_records (domain, occurred_at DESC);
CREATE INDEX mail_records_type_idx ON mail_records (type, occurred_at DESC);
CREATE INDEX mail_records_recipient_idx ON mail_records (recipient, occurred_at DESC);

-- Continuous aggregate: per-minute volume by type for the dashboard (0003 in
-- the data-model). Guarded so a non-Timescale test DB still applies the rest.
DO $$
BEGIN
    BEGIN
        EXECUTE $cagg$
            CREATE MATERIALIZED VIEW mail_volume_1m
            WITH (timescaledb.continuous) AS
            SELECT time_bucket('1 minute', occurred_at) AS bucket,
                   type,
                   count(*) AS n
            FROM mail_records
            GROUP BY bucket, type
            WITH NO DATA
        $cagg$;
    EXCEPTION WHEN others THEN
        RAISE NOTICE 'skipping continuous aggregate: %', SQLERRM;
    END;
END $$;

CREATE TABLE bounce_records (
    occurred_at    timestamptz NOT NULL DEFAULT now(),
    id             uuid NOT NULL DEFAULT gen_random_uuid(),
    kumo_id        text,
    recipient      text NOT NULL,
    domain         text,
    classification text,
    response       text,
    suppressed     boolean NOT NULL DEFAULT false,
    PRIMARY KEY (occurred_at, id)
);
CREATE INDEX bounce_records_recipient_idx ON bounce_records (recipient, occurred_at DESC);
