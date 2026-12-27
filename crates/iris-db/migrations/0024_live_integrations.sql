-- 0024_live_integrations — spec 010. Additive: nodes still running the previous
-- version keep working during a rolling upgrade.

-- Certificates. Earlier versions threw the certificate and key away, so a row
-- that is `active` without a key never was a certificate.
ALTER TABLE acme_certificates
    ADD COLUMN last_error      text CHECK (char_length(last_error) <= 500),
    ADD COLUMN attempts        integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    ADD COLUMN next_attempt_at timestamptz,
    ADD COLUMN fingerprint     text,
    ADD COLUMN dns_provider_id uuid REFERENCES dns_providers (id);
UPDATE acme_certificates SET status = 'simulated' WHERE status = 'active' AND key_pem IS NULL;
ALTER TABLE acme_certificates
    ADD CONSTRAINT acme_certificates_status_check
        CHECK (status IN ('pending', 'active', 'failed', 'expired', 'simulated')),
    ADD CONSTRAINT acme_certificates_active_check
        CHECK (status <> 'active' OR (cert_pem IS NOT NULL AND key_pem IS NOT NULL));

ALTER TABLE acme_accounts ADD COLUMN credentials_enc text;   -- AES-GCM encrypted

-- NOT VALID: nothing wrote this table before, but if a row exists it must not
-- stop the upgrade.
ALTER TABLE dns_providers
    ADD CONSTRAINT dns_providers_name_check
        CHECK (char_length(name) BETWEEN 1 AND 64) NOT VALID,
    ADD CONSTRAINT dns_providers_driver_check
        CHECK (driver = 'cloudflare') NOT VALID;

CREATE TABLE notification_channels (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 64),
    kind       text NOT NULL CHECK (kind IN ('email', 'webhook')),
    target     text NOT NULL,                    -- email address or URL
    config     jsonb NOT NULL DEFAULT '{}'::jsonb,
    secret_enc text,                             -- AES-GCM encrypted
    enabled    boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Probes. Earlier versions recorded them as sent but never mailed them.
UPDATE monitoring_probes SET status = 'failed' WHERE status = 'sent';
ALTER TABLE monitoring_probes
    ALTER COLUMN status SET DEFAULT 'queued',
    ADD CONSTRAINT monitoring_probes_status_check
        CHECK (status IN ('queued', 'sent', 'fetched', 'expired', 'failed')),
    ADD CONSTRAINT monitoring_probes_placement_check
        CHECK (placement IN ('inbox', 'spam', 'missing', 'unknown'));

-- Retention policies were stored but never carried out. On a database that holds
-- mail records an operator has to confirm before anything is deleted.
CREATE TABLE retention_state (
    id           integer PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    confirmed_at timestamptz,
    last_run_at  timestamptz,
    last_result  jsonb
);
INSERT INTO retention_state (id, confirmed_at)
SELECT 1, CASE WHEN EXISTS (SELECT 1 FROM mail_records) THEN NULL ELSE now() END;
