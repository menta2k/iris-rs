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
CREATE FUNCTION pg_temp.mask(t text) RETURNS text LANGUAGE sql AS $$
    SELECT regexp_replace(
        regexp_replace(t, '://[^/?#\s''"]*@', '://***@', 'g'),
        '(://[^?\s''"]*\?)[^\s''"]+', '\1***', 'g')
$$;

-- A cluster has its active configuration stored; it becomes the first version.
WITH first AS (
    INSERT INTO config_versions
        (created_at, author, note, revision, init_checksum, snapshot, content,
         policy_format, epoch)
    SELECT coalesce(applied_at, now()), coalesce(applied_by, 'unknown'), 'Active at upgrade',
           checksum, init_checksum,
           snapshot || jsonb_build_object(
               'global', pg_temp.mask((snapshot->'global')::text)::jsonb,
               'inbound_routes',
               pg_temp.mask(coalesce(snapshot->'inbound_routes', '[]')::text)::jsonb),
           pg_temp.mask(content), policy_format, epoch
    FROM config_state
    WHERE id = 1 AND snapshot ? 'global'
    RETURNING version
)
UPDATE config_state SET version = first.version FROM first WHERE id = 1;

DROP FUNCTION pg_temp.mask(text);
