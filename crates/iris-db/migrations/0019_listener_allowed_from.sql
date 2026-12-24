-- 0019_listener_allowed_from — per-submission-listener authorized From: domains
-- (spec 007). A guardrail: an authenticated submission whose header From: domain
-- is not on the listener's list is rejected by the rendered kumod policy.
--
-- Forward-only and additive. The default empty array preserves every existing
-- row and keeps the rendered policy byte-identical when no listener opts in.
-- Mirrors how relay_allowlist is modeled (text[]).

ALTER TABLE listeners
    ADD COLUMN IF NOT EXISTS allowed_from_domains text[] NOT NULL DEFAULT '{}';
