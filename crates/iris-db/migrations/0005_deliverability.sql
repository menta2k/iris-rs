-- 0005_deliverability — US4: DKIM, suppression mirror, TLS policy, bounce
-- handling (rules + DSN capture), feedback loops, and DMARC aggregate reports.

CREATE TABLE dkim_domains (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    domain      text NOT NULL UNIQUE,
    selector    text NOT NULL DEFAULT 'default',
    private_key text NOT NULL,            -- AES-GCM encrypted PKCS#8 PEM
    public_key  text NOT NULL,            -- base64 DER (for the DNS TXT record)
    enabled     boolean NOT NULL DEFAULT true,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

-- Durable mirror of the Redis suppression set (spec FR-029/FR-030). The live
-- set with per-entry TTL lives in Redis; this table is the queryable mirror.
CREATE TABLE suppression_entries (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    address    text NOT NULL,
    mailclass  text NOT NULL DEFAULT '',  -- '' = all classes
    reason     text NOT NULL DEFAULT '',
    source     text NOT NULL DEFAULT 'manual',
    expires_at timestamptz,               -- NULL = no expiry
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (address, mailclass)
);
CREATE INDEX suppression_expires_idx ON suppression_entries (expires_at);

CREATE TABLE tls_policies (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    domain     text NOT NULL UNIQUE,
    mode       text NOT NULL DEFAULT 'require',  -- require | relax | disable
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE bounce_rules (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    pattern        text NOT NULL,
    classification text NOT NULL,
    action         text NOT NULL DEFAULT 'suppress',  -- suppress | retry | ignore
    min_attempts   integer NOT NULL DEFAULT 1,
    suppress_ttl   integer,                            -- seconds; NULL = permanent
    builtin        boolean NOT NULL DEFAULT false,
    enabled        boolean NOT NULL DEFAULT true,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE dsn_messages (
    occurred_at    timestamptz NOT NULL DEFAULT now(),
    id             uuid NOT NULL DEFAULT gen_random_uuid(),
    verp           text,
    recipient      text,
    classification text,
    diagnostic     text,
    raw            text,
    PRIMARY KEY (occurred_at, id)
);
CREATE INDEX dsn_recipient_idx ON dsn_messages (recipient, occurred_at DESC);

CREATE TABLE feedback_loops (
    id                   uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    domain               text NOT NULL,
    endpoint             text NOT NULL DEFAULT '',
    require_verification  boolean NOT NULL DEFAULT false,
    verified             boolean NOT NULL DEFAULT false,
    created_at           timestamptz NOT NULL DEFAULT now(),
    UNIQUE (domain)
);

CREATE TABLE feedback_reports (
    occurred_at timestamptz NOT NULL DEFAULT now(),
    id          uuid NOT NULL DEFAULT gen_random_uuid(),
    feedback_type text,
    original_rcpt text,
    user_agent  text,
    raw         text,
    verified    boolean NOT NULL DEFAULT false,
    PRIMARY KEY (occurred_at, id)
);

CREATE TABLE dmarc_reports (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_name     text,
    report_id    text UNIQUE,
    domain       text,
    date_begin   timestamptz,
    date_end     timestamptz,
    received_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE dmarc_records (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    report_id    uuid NOT NULL REFERENCES dmarc_reports(id) ON DELETE CASCADE,
    source_ip    text,
    count        integer NOT NULL DEFAULT 0,
    disposition  text,
    dkim_result  text,
    spf_result   text
);
CREATE INDEX dmarc_records_report_idx ON dmarc_records (report_id);
