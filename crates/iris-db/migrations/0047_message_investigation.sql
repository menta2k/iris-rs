-- 0047_message_investigation — how a message was handled, kept with every record of
-- it (spec 041). Additive: nodes still running the previous version keep working.
-- One column per statement and no defaults: compressed tables refuse anything else.

ALTER TABLE mail_records ADD COLUMN submitted_via text;
ALTER TABLE mail_records ADD COLUMN submitted_by text;
ALTER TABLE mail_records ADD COLUMN client_address text;
ALTER TABLE mail_records ADD COLUMN submitted_at timestamptz;
ALTER TABLE mail_records ADD COLUMN vmta_group text;
ALTER TABLE mail_records ADD COLUMN source_address text;
ALTER TABLE mail_records ADD COLUMN dkim_identity text;
ALTER TABLE mail_records ADD COLUMN config_version bigint;
ALTER TABLE mail_records ADD COLUMN response_code smallint;
ALTER TABLE mail_records ADD COLUMN return_address text;

ALTER TABLE mail_events ADD COLUMN submitted_via text;
ALTER TABLE mail_events ADD COLUMN submitted_by text;
ALTER TABLE mail_events ADD COLUMN client_address text;
ALTER TABLE mail_events ADD COLUMN submitted_at timestamptz;
ALTER TABLE mail_events ADD COLUMN vmta_group text;
ALTER TABLE mail_events ADD COLUMN source_address text;
ALTER TABLE mail_events ADD COLUMN dkim_identity text;
ALTER TABLE mail_events ADD COLUMN config_version bigint;
ALTER TABLE mail_events ADD COLUMN response_code smallint;
ALTER TABLE mail_events ADD COLUMN return_address text;

-- The filters that name one sender or one address among very many. The others
-- (group, node, provider, code, version) match much of a time range anyway.
CREATE INDEX mail_records_submitted_by_idx ON mail_records (lower(submitted_by), occurred_at DESC)
    WHERE submitted_by IS NOT NULL;
CREATE INDEX mail_records_source_address_idx ON mail_records (source_address, occurred_at DESC)
    WHERE source_address IS NOT NULL;
CREATE INDEX mail_events_submitted_by_idx ON mail_events (lower(submitted_by), occurred_at DESC)
    WHERE submitted_by IS NOT NULL;
CREATE INDEX mail_events_source_address_idx ON mail_events (source_address, occurred_at DESC)
    WHERE source_address IS NOT NULL;

-- Whether the policy notes these facts, as a setting of the whole cluster.
ALTER TABLE global_settings
    ADD COLUMN record_message_facts boolean NOT NULL DEFAULT false;
