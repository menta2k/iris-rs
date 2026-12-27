# API: simulator

- `POST /simulator/run` (`routing:read`) `{ message, targets: ["active", "pending", <version>], node? }` → `{ data: { results: [{ target, revision, result }], differences: [field] } }`. 400 for an invalid message.
- `GET|POST /simulator/tests`, `PUT|DELETE /simulator/tests/{id}` (`routing:write` to change).
- `POST /simulator/tests/run { target }` → `{ data: [{ id, name, passed, expected, actual }] }`.
- Whether a recipient is suppressed is shown only with `suppression:read`; otherwise the step says that it was not checked.
