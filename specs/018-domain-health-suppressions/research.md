# Research: Domain health and suppressions

- **D1 Own rules first, Iris second.** `bounce_fault` (009) stays the default. The stored built-in rules say "5.7.1 → suppress", which is the opposite of the owner's decision, so they are deleted and "Reset" goes away.
- **D2 Patterns.** Either a status code such as `5.2.2` or `5.7.*`, or text that must occur, without regard to case. No regular expressions: harder to write correctly, and not needed for server answers.
- **D3 Actions.** `suppress` (after n bounces), `soft` (count as temporary), `ignore`. `retry`, stored by old versions, means `soft`: a final bounce cannot be retried.
- **D4 Cause.** Bounces and bounce messages for the address up to the time of the entry, from `mail_records` and `dsn_messages`; nothing new is stored.
- **D5 Import.** Lines go into a temporary table and are merged by one statement; every address is marked for the Redis lookup as in 009, whose worker does the rest.
- **D6 Checks.** `iris-selftest` already has checks for SPF, DKIM and MX. DMARC is added there, so Self Test gains it too.
- **D7 Rotation.** One pending key per domain in its own table. Switching moves it into `dkim_domains` in one transaction, and the old one into `retired`. The key file name contains the selector, so both can exist.
