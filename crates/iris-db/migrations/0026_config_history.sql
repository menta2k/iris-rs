-- 0026_config_history — every applied configuration is kept as a version (spec 011).
--
-- `snapshot` is what a restore writes back, `content` the generated policy. URLs in
-- them can contain passwords (of Redis and of webhooks), which are masked before a
-- version is saved.
CREATE TABLE config_versions (
    version       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    created_at    timestamptz NOT NULL DEFAULT now(),
    author        text NOT NULL,
    note          text CHECK (char_length(note) <= 500),
    revision      text NOT NULL,
    init_checksum text NOT NULL,
    snapshot      jsonb NOT NULL,
    content       text NOT NULL,
    policy_format integer NOT NULL CHECK (policy_format >= 1),
    epoch         bigint NOT NULL CHECK (epoch >= 0),
    restored_from bigint,
    summary       jsonb NOT NULL DEFAULT '{}'
);

CREATE FUNCTION config_versions_are_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'configuration versions cannot be changed';
END $$;
CREATE TRIGGER config_versions_immutable BEFORE UPDATE ON config_versions
    FOR EACH ROW EXECUTE FUNCTION config_versions_are_immutable();

-- The active version. Not a foreign key: numbers outlive pruned versions.
ALTER TABLE config_state ADD COLUMN version bigint;

-- A restored configuration that was not applied yet.
CREATE TABLE config_restore_pending (
    id           integer PRIMARY KEY CHECK (id = 1),
    from_version bigint NOT NULL,
    revision     text NOT NULL,
    restored_by  text NOT NULL
);

-- The same masking as `mask_credentials` in iris-core.
CREATE FUNCTION pg_temp.mask(url text) RETURNS text LANGUAGE plpgsql AS $$
DECLARE
    parts text[] := regexp_match(url, '^(.*?://)([^/?#]*)([^?#]*)(.*)$');
    host text := regexp_replace(parts[2], '^.*@', '');
    port text := substring(regexp_replace(host, '^.*\]', '') from ':(.*)$');
BEGIN
    IF parts IS NULL THEN
        RETURN url;
    ELSIF parts[3] LIKE '%://%' OR port ~ '[^0-9]' THEN
        RETURN parts[1] || '***';
    END IF;
    RETURN parts[1] || CASE WHEN parts[2] LIKE '%@%' THEN '***@' ELSE '' END || host || parts[3]
        || CASE WHEN length(parts[4]) > 1 THEN '?***' ELSE parts[4] END;
END $$;

-- A cluster has its active configuration stored; it becomes the first version. A
-- masked address replaces the whole address, wherever it is.
DO $$
DECLARE
    active config_state%ROWTYPE;
    url text;
    masked text;
    entries text;
    policy text;
    first bigint;
BEGIN
    SELECT * INTO active FROM config_state WHERE id = 1 AND snapshot ? 'global';
    IF NOT FOUND THEN
        RETURN;
    END IF;
    entries := active.snapshot::text;
    policy := active.content;
    FOR url IN
        SELECT s FROM (
            SELECT DISTINCT v #>> '{}' AS s
            FROM jsonb_path_query(active.snapshot, 'strict $.**') v
            WHERE jsonb_typeof(v) = 'string'
        ) strings
        WHERE s LIKE '%://%' ORDER BY length(s) DESC, s
    LOOP
        masked := pg_temp.mask(url);
        entries := replace(entries, to_jsonb(url)::text, to_jsonb(masked)::text);
        policy := replace(policy, url, masked);
        -- As it is written in Lua.
        policy := replace(policy,
            replace(replace(url, '\', '\\'), '''', '\'''),
            replace(replace(masked, '\', '\\'), '''', '\'''));
    END LOOP;
    INSERT INTO config_versions
        (created_at, author, note, revision, init_checksum, snapshot, content,
         policy_format, epoch)
    VALUES (coalesce(active.applied_at, now()), coalesce(active.applied_by, 'unknown'),
            'Active at upgrade', active.checksum, active.init_checksum, entries::jsonb,
            policy, active.policy_format, active.epoch)
    RETURNING version INTO first;
    UPDATE config_state SET version = first WHERE id = 1;
END $$;

DROP FUNCTION pg_temp.mask(text);
