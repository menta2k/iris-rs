// Declarative config for the generic outbound CRUD pages (US2).

export type FieldType = 'text' | 'number' | 'checkbox' | 'password'

export interface FieldSpec {
  key: string
  label: string
  type: FieldType
  default?: string | number | boolean
}

export interface ResourceSpec {
  title: string
  /** One-line explanation shown under the page title. */
  description: string
  path: string
  /** Columns to show in the list (keys into the record). */
  columns: string[]
  /** Fields in the create form. */
  fields: FieldSpec[]
  /** Permission required to create (hides the form if absent). */
  writePermission: string
  /** Read-only resources render no create form. */
  readOnly?: boolean
  /**
   * Resource supports editing an existing row (backend `PATCH /path/:id`).
   * When true, each row gets an Edit action that opens the same drawer
   * pre-filled. Omitted ⇒ create-only.
   */
  editable?: boolean
}

export const RESOURCES: Record<string, ResourceSpec> = {
  listeners: {
    title: 'Listeners',
    description: 'Inbound MX and submission listeners, with their bind address and relay rules.',
    path: '/listeners',
    columns: ['name', 'kind', 'bind', 'port', 'enabled'],
    fields: [
      { key: 'name', label: 'Name', type: 'text' },
      { key: 'kind', label: 'Kind', type: 'text', default: 'submission' },
      { key: 'bind', label: 'Bind', type: 'text', default: '0.0.0.0' },
      { key: 'port', label: 'Port', type: 'number', default: 587 },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  vmtas: {
    title: 'VMTAs',
    description: 'Virtual MTAs — each pins an egress IP, EHLO identity and outbound TLS mode.',
    path: '/vmtas',
    columns: ['name', 'ip_address', 'ehlo_domain', 'tls_mode', 'enabled'],
    fields: [
      { key: 'name', label: 'Name', type: 'text' },
      { key: 'ip_address', label: 'IP address', type: 'text' },
      { key: 'ehlo_domain', label: 'EHLO domain', type: 'text' },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  routing: {
    title: 'Routing Rules',
    description: 'Classify mail into a mail class and pin egress by recipient, sender IP or header.',
    path: '/routing-rules',
    columns: ['priority', 'match_recipient', 'mailclass', 'egress_pool', 'enabled'],
    fields: [
      { key: 'priority', label: 'Priority', type: 'number', default: 100 },
      { key: 'match_recipient', label: 'Match recipient domain', type: 'text' },
      { key: 'mailclass', label: 'Mail class', type: 'text', default: 'default' },
      { key: 'egress_pool', label: 'Egress pool', type: 'text' },
    ],
    writePermission: 'routing:write',
    editable: true,
  },
  warmup: {
    title: 'IP Warmup',
    description: 'Warm-up schedules that ramp sending volume per IP; pause or resume as needed.',
    path: '/warmup-schedules',
    columns: ['ip', 'status', 'stage'],
    fields: [
      { key: 'ip', label: 'IP', type: 'text' },
      { key: 'stage', label: 'Stage', type: 'number', default: 0 },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  blueprints: {
    title: 'Delivery Blueprints',
    description: 'Seeded delivery blueprints and their rollout status.',
    path: '/blueprints',
    columns: ['name', 'status'],
    fields: [{ key: 'name', label: 'Name', type: 'text' }],
    writePermission: 'vmta:write',
    editable: true,
  },
  automation: {
    title: 'Shaping Automation',
    description: 'Traffic-shaping automation (TSA) rules and their current status.',
    path: '/automation-rules',
    columns: ['name', 'status'],
    fields: [{ key: 'name', label: 'Name', type: 'text' }],
    writePermission: 'vmta:write',
    editable: true,
  },
  // US4 deliverability
  dkim: {
    title: 'DKIM Domains',
    description: 'Signing domains and selectors. Generate a key, then publish the TXT record.',
    path: '/dkim-domains',
    columns: ['domain', 'selector', 'enabled', 'txt_record'],
    fields: [
      { key: 'domain', label: 'Domain', type: 'text' },
      { key: 'selector', label: 'Selector', type: 'text', default: 'default' },
    ],
    writePermission: 'dkim:write',
  },
  suppressions: {
    title: 'Suppressions',
    description: 'Addresses blocked from sending, with optional TTL and per-mail-class scope.',
    path: '/suppressions',
    columns: ['address', 'mailclass', 'reason', 'source', 'expires_at'],
    fields: [
      { key: 'address', label: 'Address', type: 'text' },
      { key: 'reason', label: 'Reason', type: 'text' },
      { key: 'ttl_secs', label: 'TTL (seconds, 0 = permanent)', type: 'number', default: 0 },
    ],
    writePermission: 'suppression:write',
  },
  tls: {
    title: 'TLS Policy',
    description: 'Per-domain outbound TLS policy for receivers with broken certificates.',
    path: '/tls-policies',
    columns: ['domain', 'mode'],
    fields: [
      { key: 'domain', label: 'Domain', type: 'text' },
      { key: 'mode', label: 'Mode (require/relax/disable)', type: 'text', default: 'require' },
    ],
    writePermission: 'dkim:write',
  },
  feedbackLoops: {
    title: 'Feedback Loops',
    description: 'FBL endpoints and domains, with verification status.',
    path: '/feedback-loops',
    columns: ['domain', 'endpoint', 'require_verification', 'verified'],
    fields: [
      { key: 'domain', label: 'Domain', type: 'text' },
      { key: 'endpoint', label: 'Endpoint', type: 'text' },
      { key: 'require_verification', label: 'Require verification', type: 'checkbox' },
    ],
    writePermission: 'suppression:write',
  },
  bounces: {
    title: 'Bounces',
    description: 'Recent bounces with recipient, classification and the receiver response.',
    path: '/bounces',
    columns: ['recipient', 'domain', 'classification', 'response', 'occurred_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  dsn: {
    title: 'Bounce Actions (DSN)',
    description: 'Delivery status notifications generated for undeliverable mail.',
    path: '/dsn-messages',
    columns: ['recipient', 'classification', 'diagnostic', 'occurred_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  feedbackReports: {
    title: 'Feedback Reports',
    description: 'ARF complaint reports received from mailbox providers.',
    path: '/feedback-reports',
    columns: ['feedback_type', 'original_rcpt', 'verified', 'occurred_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  dmarc: {
    title: 'DMARC Reports',
    description: 'Aggregate DMARC reports grouped by reporting organization and domain.',
    path: '/dmarc/reports',
    columns: ['org_name', 'domain', 'report_id', 'received_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  // US5 inbound
  inboundRoutes: {
    title: 'Inbound Routes',
    description: 'Route inbound mail to a maildir, a forward smarthost or a webhook, with optional spam scanning.',
    path: '/inbound-routes',
    columns: ['domain', 'type', 'destination', 'spam_scan', 'enabled'],
    fields: [
      { key: 'domain', label: 'Domain', type: 'text' },
      { key: 'kind', label: 'Type (maildir/forward/webhook)', type: 'text', default: 'maildir' },
      { key: 'destination', label: 'Destination', type: 'text' },
      { key: 'spam_scan', label: 'Spam scan (off/tag/enforce)', type: 'text', default: 'off' },
    ],
    writePermission: 'webhook:write',
    editable: true,
  },
  rspamd: {
    title: 'Rspamd Results',
    description: 'Spam-scan results for inbound mail: score and action per message.',
    path: '/rspamd-results',
    columns: ['message_id', 'score', 'action', 'occurred_at'],
    fields: [],
    writePermission: 'rspamd:read',
    readOnly: true,
  },
  // US6 monitoring (password is write-only; never shown in the list)
  monitoringAccounts: {
    title: 'Inbox Accounts',
    description: 'Seed mailbox accounts (IMAP/POP3) used to measure inbox placement.',
    path: '/monitoring/accounts',
    columns: ['provider', 'protocol', 'host', 'username', 'enabled'],
    fields: [
      { key: 'provider', label: 'Provider', type: 'text' },
      { key: 'protocol', label: 'Protocol (imap/pop3)', type: 'text', default: 'imap' },
      { key: 'host', label: 'Host', type: 'text' },
      { key: 'port', label: 'Port', type: 'number', default: 993 },
      { key: 'username', label: 'Username', type: 'text' },
      { key: 'password', label: 'Password', type: 'password' },
    ],
    writePermission: 'monitoring:write',
  },
  monitoringProbes: {
    title: 'Inbox Probes',
    description: 'Probe messages sent to seed inboxes, with their inbox-vs-spam placement.',
    path: '/monitoring/probes',
    columns: ['subject', 'status', 'placement', 'sent_at'],
    fields: [
      { key: 'account_id', label: 'Account ID', type: 'text' },
      { key: 'subject', label: 'Subject (optional)', type: 'text' },
    ],
    writePermission: 'monitoring:write',
  },
  // US7 operations
  classifications: {
    title: 'Subject Classifications',
    description: 'Match rules that classify message subjects, optionally using the LLM.',
    path: '/subject-classifications',
    columns: ['name', 'pattern', 'label', 'use_llm'],
    fields: [
      { key: 'name', label: 'Name', type: 'text' },
      { key: 'pattern', label: 'Pattern', type: 'text' },
      { key: 'label', label: 'Label', type: 'text' },
      { key: 'use_llm', label: 'Use LLM', type: 'checkbox' },
    ],
    writePermission: 'settings:write',
  },
  eventProcessors: {
    title: 'Event Processors',
    description: 'Outbound event drivers (redis / webhook / greenarrow) and their endpoints.',
    path: '/event-processors',
    columns: ['name', 'driver', 'endpoint', 'enabled'],
    fields: [
      { key: 'name', label: 'Name', type: 'text' },
      { key: 'driver', label: 'Driver (redis/webhook/greenarrow)', type: 'text', default: 'redis' },
      { key: 'endpoint', label: 'Endpoint', type: 'text' },
    ],
    writePermission: 'settings:write',
  },
  certificates: {
    title: 'TLS Certificates (ACME)',
    description: "Let's Encrypt certificates — issue, renew and track expiry per domain.",
    path: '/acme/certificates',
    columns: ['domain', 'status', 'expires_at'],
    fields: [{ key: 'domain', label: 'Domain', type: 'text' }],
    writePermission: 'settings:write',
  },
  retention: {
    title: 'Retention Policies',
    description: 'Per-table TimescaleDB compression and drop policies for observability data.',
    path: '/retention',
    columns: ['table_name', 'compress_after_days', 'drop_after_days'],
    fields: [],
    writePermission: 'settings:read',
    readOnly: true,
  },
  // US8 injection (password is write-only; never shown)
  injectionCredentials: {
    title: 'Injection API Credentials',
    description: 'GreenArrow-compatible credentials for the injection listener, with recipient caps.',
    path: '/injection-credentials',
    columns: ['name', 'username', 'enabled', 'max_recipients'],
    fields: [
      { key: 'name', label: 'Name', type: 'text' },
      { key: 'username', label: 'Username', type: 'text' },
      { key: 'password', label: 'Password', type: 'password' },
      { key: 'max_recipients', label: 'Max recipients', type: 'number', default: 1000 },
    ],
    writePermission: 'injection:write',
  },
}
