-- 0022_seed_node_scope — carry per-node identity stored by <= v0.3.0 over to the
-- per-node scope introduced in 0021 (spec 008).
--
-- Up to v0.3.0 a node's listeners and egress IPs lived only on its registry row
-- (cluster_nodes.listeners / owned_egress_ips). 0021 moved the source of truth to
-- listeners.node_id / vmtas.owner_node without copying the existing data.
--
-- seed_node_scope(node) copies one node's registry identity into the catalog. It
-- runs here for every known node, and from the registry repository when a node
-- registers for the first time (so `cluster.identity` in iris.yaml still seeds).
-- It never overwrites operator intent: a listener already scoped to the node on
-- the same bind:port is kept, and only VMTAs without an owner are assigned.
CREATE OR REPLACE FUNCTION seed_node_scope(p_node_id text) RETURNS void
LANGUAGE plpgsql AS $$
DECLARE
    src       jsonb;
    v_bind    text;
    v_port    integer;
    v_base    text;
    v_name    text;
    v_attempt integer;
BEGIN
    FOR src IN
        SELECT e.value
        FROM cluster_nodes c, jsonb_array_elements(c.listeners) AS e
        WHERE c.node_id = p_node_id
    LOOP
        v_bind := coalesce(nullif(src->>'bind', ''), '0.0.0.0');
        v_port := (src->>'port')::integer;
        CONTINUE WHEN EXISTS (
            SELECT 1 FROM listeners x
            WHERE x.node_id = p_node_id AND x.bind = v_bind AND x.port = v_port
        );

        -- Listener names are unique across the catalog, but nodes commonly reuse
        -- one ("mx"), so qualify it with the node. Kept within the API's 64 chars.
        v_base := left(coalesce(nullif(src->>'name', ''), v_bind || ':' || v_port)
                       || '@' || p_node_id, 60);
        v_name := v_base;
        v_attempt := 1;
        WHILE EXISTS (SELECT 1 FROM listeners x WHERE x.name = v_name) LOOP
            v_attempt := v_attempt + 1;
            v_name := v_base || '-' || v_attempt;
        END LOOP;

        INSERT INTO listeners (name, kind, bind, port, hostname, relay_allowlist,
            tls_enabled, tls_cert_path, tls_key_path, require_auth, max_message_size,
            allowed_from_domains, node_id, enabled)
        VALUES (
            v_name,
            coalesce(nullif(src->>'kind', ''), 'inbound-mx'),
            v_bind,
            v_port,
            coalesce(src->>'hostname', ''),
            ARRAY(SELECT jsonb_array_elements_text(coalesce(src->'relay_allowlist', '[]'))),
            coalesce((src->>'tls_enabled')::boolean, false),
            coalesce(src->>'tls_cert_path', ''),
            coalesce(src->>'tls_key_path', ''),
            coalesce((src->>'require_auth')::boolean, false),
            coalesce((src->>'max_message_size')::bigint, 0),
            ARRAY(SELECT jsonb_array_elements_text(coalesce(src->'allowed_from_domains', '[]'))),
            p_node_id,
            coalesce((src->>'enabled')::boolean, true)
        );
    END LOOP;

    -- An IP claimed by more than one node is a registration conflict: leave it
    -- unowned for the operator to resolve.
    UPDATE vmtas v SET owner_node = p_node_id, updated_at = now()
    FROM cluster_nodes c
    WHERE c.node_id = p_node_id
      AND v.owner_node IS NULL
      AND c.owned_egress_ips ? v.ip_address
      AND NOT EXISTS (
          SELECT 1 FROM cluster_nodes o
          WHERE o.node_id <> p_node_id AND o.owned_egress_ips ? v.ip_address
      );
END;
$$;

SELECT seed_node_scope(node_id) FROM cluster_nodes ORDER BY node_id;
