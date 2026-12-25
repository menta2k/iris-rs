-- Spec 004 US4: inbound-route delivery options.
-- match_kind selects whether `domain` is compared against the full recipient
-- address or just its domain (address matches take precedence, FR-033).
-- webhook_sign marks a webhook route as HMAC-signed; the secret itself is never
-- stored here in plaintext (kumod reads it from its env at runtime, FR-032).
ALTER TABLE inbound_routes
    ADD COLUMN IF NOT EXISTS match_kind text NOT NULL DEFAULT 'domain',
    ADD COLUMN IF NOT EXISTS webhook_sign boolean NOT NULL DEFAULT false;

ALTER TABLE inbound_routes
    ADD CONSTRAINT inbound_routes_match_kind_chk
    CHECK (match_kind IN ('address', 'domain'));
