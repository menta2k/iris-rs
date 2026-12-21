-- 0008_operations — US7: global settings (singleton), subject classifications,
-- event processors, retention policies, system-monitor settings, and ACME
-- account/certificate/DNS-provider records.

CREATE TABLE global_settings (
    id                        integer PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    bounce_domain             text NOT NULL DEFAULT '',
    suppression_ttl_secs      bigint NOT NULL DEFAULT 2592000,
    auto_suppress_hard_bounces boolean NOT NULL DEFAULT true,
    soft_bounce_threshold     integer NOT NULL DEFAULT 5,
    fbl_require_verification  boolean NOT NULL DEFAULT true,
    updated_at                timestamptz NOT NULL DEFAULT now()
);
INSERT INTO global_settings (id) VALUES (1) ON CONFLICT DO NOTHING;

CREATE TABLE subject_classifications (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL,
    pattern    text NOT NULL,
    label      text NOT NULL,
    use_llm    boolean NOT NULL DEFAULT false,
    enabled    boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE event_processors (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL,
    driver     text NOT NULL DEFAULT 'redis',   -- redis | webhook | greenarrow
    endpoint   text NOT NULL DEFAULT '',
    enabled    boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE retention_policies (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    table_name     text NOT NULL UNIQUE,
    compress_after_days integer NOT NULL DEFAULT 7,
    drop_after_days     integer NOT NULL DEFAULT 90,
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE monitor_settings (
    id           integer PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    enabled      boolean NOT NULL DEFAULT false,
    notify_email text NOT NULL DEFAULT '',
    thresholds   jsonb NOT NULL DEFAULT '{}'::jsonb,
    updated_at   timestamptz NOT NULL DEFAULT now()
);
INSERT INTO monitor_settings (id) VALUES (1) ON CONFLICT DO NOTHING;

CREATE TABLE acme_accounts (
    id            uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    email         text NOT NULL,
    directory_url text NOT NULL,
    status        text NOT NULL DEFAULT 'pending',
    created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE acme_certificates (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    domain     text NOT NULL UNIQUE,
    status     text NOT NULL DEFAULT 'pending',   -- pending | active | failed | expired
    cert_pem   text,
    key_pem    text,                               -- AES-GCM encrypted
    expires_at timestamptz,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE dns_providers (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL,
    driver     text NOT NULL,
    config_enc text NOT NULL DEFAULT '',           -- AES-GCM encrypted JSON
    created_at timestamptz NOT NULL DEFAULT now()
);
