-- 0014_listener_parity — bring listeners to parity with the original iris model.
--
-- Adds the EHLO hostname, explicit TLS cert/key (STARTTLS), SMTP AUTH toggle and
-- a max message size. Forward-only and additive: the legacy `role`/`tls_mode`
-- columns from 0003 are left in place (unused) so this migration stays
-- non-destructive and 0003 keeps its checksum.

ALTER TABLE listeners
    ADD COLUMN IF NOT EXISTS hostname         text   NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS tls_enabled      boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS tls_cert_path    text   NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS tls_key_path     text   NOT NULL DEFAULT '',
    ADD COLUMN IF NOT EXISTS require_auth     boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS max_message_size bigint NOT NULL DEFAULT 0
        CHECK (max_message_size >= 0);
