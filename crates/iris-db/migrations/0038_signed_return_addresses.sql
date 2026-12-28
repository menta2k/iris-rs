-- Signed return addresses as a setting of the whole cluster (spec 026).
ALTER TABLE global_settings
    ADD COLUMN signed_return_addresses boolean NOT NULL DEFAULT false;

-- The secret with which all nodes sign. Iris makes it when it is needed first, and keeps it
-- when the setting is turned off: bounces can arrive days later.
CREATE TABLE return_address_secret (
    id         smallint PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    secret_enc text NOT NULL CHECK (secret_enc <> ''),
    created_at timestamptz NOT NULL DEFAULT now()
);
