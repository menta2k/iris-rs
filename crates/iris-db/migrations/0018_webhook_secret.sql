-- Spec 004 US4 (T033): per-route webhook signing secret, AES-GCM encrypted at
-- rest. Stored as the base64 token produced by iris-secrets (never plaintext);
-- empty string means the route is unsigned. The secret is NEVER rendered into the
-- cluster-published policy — each node decrypts it and materializes it to a 0600
-- env file that kumod reads as IRIS_WEBHOOK_SECRET_<n> (FR-032, same discipline as
-- DKIM key_path).
ALTER TABLE inbound_routes
    ADD COLUMN IF NOT EXISTS webhook_secret text NOT NULL DEFAULT '';
