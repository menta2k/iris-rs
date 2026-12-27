-- 0034_policy_tests — messages with an expected result, to test the policy with before it
-- is applied (spec 019).

CREATE TABLE policy_tests (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL UNIQUE CHECK (char_length(name) BETWEEN 1 AND 100),
    message    jsonb NOT NULL,
    expected   jsonb NOT NULL,
    created_by text NOT NULL DEFAULT '',
    updated_at timestamptz NOT NULL DEFAULT now()
);
