-- 0028_provider_statistics — mail per hour and mailbox provider (spec 013).
-- Additive: nodes still running the previous version keep working. Their records have
-- no provider, so the statistics job decides it from the recipient's domain.

-- Without a default in the same statement: that is refused for compressed tables.
-- Rows from before have no time; the job works through them once.
ALTER TABLE mail_records ADD COLUMN provider text, ADD COLUMN ingested_at timestamptz;
ALTER TABLE mail_records ALTER COLUMN ingested_at SET DEFAULT now();
CREATE INDEX mail_records_ingested_idx ON mail_records (ingested_at);

ALTER TABLE mail_events ADD COLUMN provider text, ADD COLUMN ingested_at timestamptz;
ALTER TABLE mail_events ALTER COLUMN ingested_at SET DEFAULT now();
CREATE INDEX mail_events_occurred_idx ON mail_events (occurred_at DESC);
CREATE INDEX mail_events_ingested_idx ON mail_events (ingested_at);

-- From the message a complaint names, else from the recipient's domain.
ALTER TABLE feedback_reports ADD COLUMN provider text, ADD COLUMN egress_source text;
CREATE INDEX feedback_reports_occurred_idx ON feedback_reports (occurred_at);

CREATE TABLE mail_stats_hourly (
    hour          timestamptz NOT NULL,
    provider      text NOT NULL,
    egress_source text NOT NULL,
    domain        text NOT NULL,
    kind          text NOT NULL CHECK (kind IN ('delivered', 'bounced', 'expired', 'deferred',
                                                'received', 'complained', 'other')),
    count         bigint NOT NULL CHECK (count >= 1),
    PRIMARY KEY (hour, provider, egress_source, domain, kind)
);

-- Whether a provider or source has ever reported a complaint.
CREATE INDEX mail_stats_complained_idx ON mail_stats_hourly (provider, egress_source)
    WHERE kind = 'complained';

-- Everything received before processed_until, and everything that happened since
-- backfilled_from, is counted.
CREATE TABLE statistics_state (
    id              integer PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    processed_until timestamptz NOT NULL DEFAULT now(),
    backfilled_from timestamptz NOT NULL DEFAULT date_trunc('hour', now(), 'UTC') + interval '1 hour',
    backfill_done   boolean NOT NULL DEFAULT false
);
INSERT INTO statistics_state (id) VALUES (1);
