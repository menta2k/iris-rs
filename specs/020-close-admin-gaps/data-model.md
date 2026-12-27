# Data model and state transitions

Reuse existing persistent entities. These are boundary and view models. Each field below is a constraint referenced by implementation tasks.

| Field | Rule |
| --- | --- |
| Access.new_password | Personal change, user create and admin reset use the same minimum of 12 Unicode scalar values. Never trim or echo. Personal change also verifies current password. |
| Access.roles | Full replacement with distinct known role names. Preserve omitted fields and the last enabled owner. |
| Credential.password | Required on mailbox and injection creation or rotation. Reject missing or whitespace-only input, preserve other characters exactly. Write-only, clear on close or completion. |
| Action.target | Resource, immutable ID and intended action captured before confirmation. Use collection identity for seeding or channel tests. One in-flight submission per target. |
| Search.q | Optional trimmed literal case-insensitive substring over visible column values. Blank means unfiltered. Preserve existing domain filters. |
| Search.page | Positive, one-based, default 1. Reset on query, resource or size change. Clamp after a shrinking result with one corrective request. |
| Search.page_size | Default 50, supported UI choices 25, 50, 100. Preserve existing server maximum of 200. |
| Page.total | Nonnegative count of matching parent rows before slicing. No double-counting joined records. |
| View.generation | Monotonic selection identifier per view. Only the current request may commit rows, totals, options, details, errors or busy state. |
| Monitor.thresholds | JSON object. Preserve unknown keys and existing values on round-trip. Reject malformed or non-object edits before saving. |
| Monitor.notify_email | String stored with the enabled flag, preserve empty values. Test delivery uses configured channels. |
| Evidence.selection | Match resource and parent ID. Probe raw text is nullable. Events and DMARC records can be empty. Render as escaped text and clear on close. |
| Stream.state | Off → connecting → live only after a successful event-stream response. EOF or transient error → retrying → connecting. Denial → stopped with explanation. Stop or unmount cancels reader and timer. |
| Stream.delay | Retry after 1, 2, 4, 8, 16, then 30 seconds capped. Reset after a stable connection (30 seconds). One timer per active subscription. |
