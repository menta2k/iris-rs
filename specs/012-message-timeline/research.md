# Research: Message timeline

Checked against kumod 2026.12.14 with a test policy.

- **D1 Separate table for what is not final.** Chosen over storing every event twice: with details off nothing grows. The timeline and later statistics read both tables. Rejected: replacing `mail_records`, because the dashboard, lists and suppression logic depend on one row per message.
- **D2 Identity of an event.** SHA-256 over the record with sorted keys, shortened to 32 hex digits. A redelivered stream entry is the same record, so it gets the same key. Two attempts differ in `event_time` and `num_attempts`. A unique index on (`event_key`, `occurred_at`) suffices without a lock, because the time is part of the record.
- **D3 Time.** Records carry `timestamp` (seconds) and `event_time` (nanoseconds). `event_time` is preferred; without it several events of one second lose their order.
- **D4 Final or not.** Not final: `Reception`, `TransientFailure`, `Delayed`, `AdminRebind`, `DeferredInjectionRebind`, `XferOut`, `XferIn`. The policy filter only drops the first two, so an `AdminRebind` (written by "retry now") claims the message id today and the later delivery is lost. This is fixed for everybody.
- **D5 Setting.** `global_settings.record_message_events`, copied into the snapshot and left out of its JSON when false, so revisions of existing installations do not change.
- **D6 Linking.** Bounce messages: the message id is in the signed return address, which the DSN worker already verifies. Complaints: `Original-Mail-From` holds the same address. Only a verified signature links.
- **D7 Search.** By `lower(recipient)`, `lower(sender)` or id, each with an index that includes the time. No search by domain or free text: not selective.
- **D8 Estimate.** Messages per day (last 7 days) times 1 to 3 events times a measured size per event including indexes. Measured during implementation and kept as a constant.
