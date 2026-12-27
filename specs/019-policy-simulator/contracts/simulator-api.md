# API: simulator

- `POST /simulator/run` (`routing:read`) `{ message, targets: ["active", "pending", <version>], node? }` → `{ data: { results: [{ target, revision, result }], differences: [field] } }`. 400 for an invalid message, 404 for a missing version, 503 if other simulations still run.
- `GET|POST /simulator/tests`, `PUT|DELETE /simulator/tests/{id}` (`routing:write` to change).
- `POST /simulator/tests/run { target, node? }` → `{ data: [{ id, name, passed, expected, actual }], revision, suppressions_checked }`. `actual` is null for tests that were not run within 10 seconds.
- Whether a recipient is suppressed is shown only with `suppression:read`; otherwise the step says that it was not checked.
