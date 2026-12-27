# Quickstart: Message timeline

1. `cargo test -p iris-core -p iris-db -p iris-workers -p iris-policy -p iris-api` with `IRIS_TEST_DATABASE_URL` and `IRIS_TEST_REDIS_URL` set. Expected: nothing skipped.
2. Start Iris with a real kumod. Send a message that is delivered. **Monitoring → Message Search**, enter the recipient: one message, one event, and a note that details are off.
3. **Operations Console → Global Settings**: read the estimate, turn on message details, save, **Apply config**.
4. Send to a server that refuses first. The timeline shows reception, attempts with answers, and the result.
5. Turn it off, apply: the policy equals the one of step 2.
