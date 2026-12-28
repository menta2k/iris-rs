# Quickstart: API keys

1. **Access & Security → API Keys → + New API key**, copy the key.
2. `curl -H "Authorization: Bearer $IRIS_API_KEY" http://<iris>:8080/api/v1/auth/me` shows your user and permissions.
3. Revoke the key; the same call gives 401.

Tests: `cargo test -p iris-api --test contract -- api_keys`, `npx vitest run tests/api-keys.spec.ts`.
