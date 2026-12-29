-- The automatic switch of the database (spec 033).

-- The timeline of the last primary whose data a server has. A new primary writes it, and Iris
-- uses the server only once a standby has it too.
CREATE TABLE database_primary (
    one      boolean PRIMARY KEY DEFAULT true CHECK (one),
    timeline integer NOT NULL
);
INSERT INTO database_primary (timeline) VALUES (0);

CREATE TABLE database_switches (
    number      bigint PRIMARY KEY,
    server      text NOT NULL,
    switched_at timestamptz NOT NULL DEFAULT now()
);

-- The last repair of each server. `problem` is empty if it worked.
CREATE TABLE database_repairs (
    server   text PRIMARY KEY,
    node_id  text NOT NULL,
    problem  text NOT NULL,
    tried_at timestamptz NOT NULL DEFAULT now()
);

INSERT INTO alert_rules (name, kind, params, severity, for_secs) VALUES
    ('Database moved', 'database_moved', '{}', 'warning', 0)
ON CONFLICT (name) DO NOTHING;
