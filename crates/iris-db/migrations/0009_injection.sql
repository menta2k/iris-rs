-- 0009_injection — US8: GreenArrow-compatible injection credentials. Each row
-- is a managed credential the injection listener authenticates against; the
-- password is AES-GCM encrypted at rest.

CREATE TABLE injection_credentials (
    id             uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name           text NOT NULL,
    username       text NOT NULL UNIQUE,
    password       text NOT NULL,                 -- AES-GCM encrypted
    enabled        boolean NOT NULL DEFAULT true,
    max_recipients integer NOT NULL DEFAULT 1000,
    created_at     timestamptz NOT NULL DEFAULT now(),
    updated_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX injection_credentials_username_idx ON injection_credentials (username);
