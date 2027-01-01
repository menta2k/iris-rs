// Declarative config for the generic outbound CRUD pages (US2).

import type { IntegrationName } from '../../services/integrations'

export type FieldType =
  | 'text'
  | 'number'
  | 'checkbox'
  | 'password'
  /** A secret of several lines, such as a private key. Never shown again. */
  | 'secret-text'
  | 'select'
  | 'list'
  | 'json'
  | 'conditions'

export interface SelectOption {
  label: string
  value: string
  /** Heading that it is listed under. */
  group?: string
}

/** Where a `select` gets its choices when the page opens. */
export type OptionsSource = 'cluster-nodes' | 'monitoring-accounts' | 'egress-targets'

/** What a row action achieved, in words. */
export interface ActionNote {
  ok: boolean
  text: string
}

export interface FieldSpec {
  key: string
  label: string
  type: FieldType
  default?: string | number | boolean
  /** For `select`: the static choices. */
  options?: SelectOption[]
  /**
   * For `select`: load the choices at runtime instead of listing them here.
   * `cluster-nodes` fetches the cluster node list (`GET /cluster/nodes`) and
   * prepends a "none" choice (empty value). In a non-clustered deployment the
   * fetch yields no nodes, so only the "none" choice shows and behavior is
   * unchanged. See spec 008 (per-node scope).
   */
  optionsSource?: OptionsSource
  /** For `optionsSource` selects: label of the empty/"none" choice. */
  noneLabel?: string
  /** Hint text (e.g. for `list` textareas). */
  placeholder?: string
  /** Show this field only when another field's value is one of `equals`. */
  showWhen?: { field: string; equals: string[] }
  /** Client-side required: blank fails validation before submit. */
  required?: boolean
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
  /** Texts to show for values of a column. */
  valueLabels?: Record<string, Record<string, string>>
  /** Headers that differ from the field's name. */
  columnLabels?: Record<string, string>
  /** Integration behind this page: shows whether it is live, simulated or off. */
  integration?: IntegrationName
  /** Permission required to create (hides the form if absent). */
  writePermission: string
  credentials?: boolean
  signing?: boolean
  paged?: boolean
  /** Read-only resources render no create form. */
  readOnly?: boolean
  /**
   * Resource supports editing an existing row (backend `PATCH /path/:id`).
   * When true, each row gets an Edit action that opens the same drawer
   * pre-filled. Omitted ⇒ create-only.
   */
  editable?: boolean
  /**
   * Resource supports deleting a row (backend `DELETE /path/:id`). When true,
   * each row gets a Delete action (with confirmation). Only enable it where a
   * DELETE route exists. Omitted ⇒ no delete.
   */
  deletable?: boolean
  /**
   * Resource is written via a single upsert endpoint (`PUT /path` with the full
   * body) keyed on a natural field, instead of `POST /path` + `PATCH /path/:id`.
   * Create and Edit both PUT the whole record. Use `keyField` to name the
   * natural key so the Edit label and change-detection behave.
   */
  upsert?: boolean
  /** Natural-key field for an `upsert` resource (e.g. `table_name`). */
  keyField?: string
  /** Singular noun for buttons/drawer (overrides the naive `title` de-pluralize). */
  singular?: string
  /**
   * Optional one-shot action shown as a header button (POST to `path`). Used for
   * endpoints like "run now" that act on the whole resource rather than a row.
   */
  action?: {
    label: string
    /** Label shown while the request is in flight. */
    busyLabel: string
    /** POST target (service base path is prepended, e.g. `/retention/run`). */
    path: string
    permission: string
  }
  /** Optional button on each row: POST to `<path>/<id>/<suffix>`. */
  rowAction?: {
    label: string
    suffix: string
    permission: string
    /** Boolean column that says the action is already done. */
    doneKey?: string
    /** Question to confirm first. */
    confirm?: string
    /** Describes the answer (its `data`). */
    note?: (data: Record<string, unknown>) => ActionNote
    /** Rows that have the button; all of them if left out. */
    when?: (row: Record<string, unknown>) => boolean
  }
}

export const RESOURCES: Record<string, ResourceSpec> = {
  listeners: {
    title: 'Listeners',
    description: 'Inbound MX and submission listeners, with their bind address and relay rules.',
    path: '/listeners',
    columns: ['name', 'kind', 'bind', 'port', 'hostname', 'node_id', 'tls_enabled', 'enabled'],
    fields: [
      { key: 'name', label: 'Name', type: 'text', required: true },
      {
        key: 'kind',
        label: 'Type',
        type: 'select',
        default: 'submission',
        options: [
          { label: 'Submission (authenticated senders relay outbound)', value: 'submission' },
          { label: 'Inbound MX (accepts mail, relays only for loopback)', value: 'inbound-mx' },
        ],
      },
      { key: 'bind', label: 'Bind address', type: 'text', default: '0.0.0.0' },
      { key: 'port', label: 'Port', type: 'number', default: 587 },
      { key: 'hostname', label: 'Hostname (EHLO)', type: 'text', placeholder: 'mx.example.com', required: true },
      {
        key: 'relay_allowlist',
        label: 'Relay hosts (one CIDR/IP per line; loopback is always allowed)',
        type: 'list',
        placeholder: '10.0.0.0/8\n192.168.1.5',
      },
      { key: 'tls_enabled', label: 'Enable TLS / STARTTLS', type: 'checkbox', default: false },
      { key: 'tls_cert_path', label: 'TLS certificate path', type: 'text', placeholder: '/opt/kumomta/etc/tls/mx.pem' },
      { key: 'tls_key_path', label: 'TLS private key path', type: 'text', placeholder: '/opt/kumomta/etc/tls/mx.key' },
      { key: 'require_auth', label: 'Require SMTP AUTH', type: 'checkbox', default: false },
      { key: 'max_message_size', label: 'Max message size (bytes, 0 = no cap)', type: 'number', default: 0 },
      {
        key: 'allowed_from_domains',
        label: 'Allowed From domains (one per line; empty = no restriction)',
        type: 'list',
        placeholder: 'example.com\nexample.net',
        showWhen: { field: 'kind', equals: ['submission'] },
      },
      {
        key: 'node_id',
        label: 'Scope (which cluster node binds this listener)',
        type: 'select',
        default: '',
        optionsSource: 'cluster-nodes',
        noneLabel: 'All nodes',
      },
      { key: 'enabled', label: 'Enabled', type: 'checkbox', default: true },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  vmtas: {
    title: 'VMTAs',
    description: 'Virtual MTAs — each pins an egress IP, EHLO identity and outbound TLS mode.',
    path: '/vmtas',
    columns: ['name', 'ip_address', 'ehlo_domain', 'tls_mode', 'owner_node', 'enabled'],
    fields: [
      { key: 'name', label: 'Name', type: 'text', required: true },
      { key: 'ip_address', label: 'IP address (one address, without a mask)', type: 'text' },
      { key: 'ehlo_domain', label: 'EHLO domain', type: 'text' },
      {
        key: 'tls_mode',
        label: 'Outbound TLS mode',
        type: 'select',
        default: 'opportunistic',
        options: [
          { label: 'Opportunistic (try TLS, verify cert, fall back to cleartext)', value: 'opportunistic' },
          { label: 'Opportunistic insecure (try TLS, skip cert check)', value: 'opportunistic_insecure' },
          { label: 'Required (STARTTLS + valid cert)', value: 'required' },
          { label: 'Required insecure (STARTTLS, skip cert check)', value: 'required_insecure' },
          { label: 'Disabled (never STARTTLS)', value: 'disabled' },
        ],
      },
      {
        key: 'egress_identity',
        label: 'Egress identity (optional; overrides EHLO/HELO name for this source)',
        type: 'text',
        placeholder: 'mail.example.com',
      },
      {
        key: 'proxy_server',
        label: 'Proxy server (optional SOCKS5 relay for egress, e.g. cross-node)',
        type: 'text',
        placeholder: 'socks5://10.0.0.5:1080',
      },
      {
        key: 'owner_node',
        label: 'Owner node (cluster node that binds this egress IP; peers proxy to it)',
        type: 'select',
        default: '',
        optionsSource: 'cluster-nodes',
        noneLabel: 'Unmanaged',
      },
      { key: 'enabled', label: 'Enabled', type: 'checkbox', default: true },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  routing: {
    title: 'Routing Rules',
    description:
      'Send mail through a VMTA group or a single VMTA by what it matches: a recipient domain, a full recipient email address, the sender’s IP/CIDR, the domain of the From address, or a classifying header.',
    path: '/routing-rules',
    columns: ['name', 'priority', 'match_type', 'egress_pool', 'enabled'],
    fields: [
      {
        key: 'name',
        label: 'Name (shown in Mail Logs and on the dashboard)',
        type: 'text',
        required: true,
        placeholder: 'Newsletters',
      },
      { key: 'priority', label: 'Priority (lower wins)', type: 'number', default: 100 },
      {
        key: 'match_type',
        label: 'Match on',
        type: 'select',
        default: 'recipient_domain',
        options: [
          { label: 'Recipient domain', value: 'recipient_domain' },
          { label: 'Recipient email address', value: 'recipient_email' },
          { label: 'Sender IP / CIDR', value: 'sender_ip' },
          { label: 'From domain (of the message)', value: 'sender_domain' },
          { label: 'Header (mail class)', value: 'mailclass' },
        ],
      },
      {
        key: 'match_recipient',
        label: 'Recipient (domain or email)',
        type: 'text',
        placeholder: 'example.com  or  user@example.com',
        showWhen: { field: 'match_type', equals: ['recipient_domain', 'recipient_email'] },
      },
      {
        key: 'match_sender_ip',
        label: 'Sender IP / CIDR',
        type: 'text',
        placeholder: '203.0.113.7',
        showWhen: { field: 'match_type', equals: ['sender_ip'] },
      },
      {
        key: 'match_sender_domain',
        label: 'Domain of the From address',
        type: 'text',
        placeholder: 'news.example.com',
        showWhen: { field: 'match_type', equals: ['sender_domain'] },
      },
      {
        key: 'match_header',
        label: 'Header name (single mail-class match)',
        type: 'text',
        placeholder: 'X-Mail-Class',
        showWhen: { field: 'match_type', equals: ['mailclass'] },
      },
      {
        key: 'match_conditions',
        label: 'Chained conditions (matches if ANY row matches)',
        type: 'conditions',
        showWhen: { field: 'match_type', equals: ['mailclass'] },
      },
      {
        key: 'mailclass',
        label: 'Mail class',
        type: 'text',
        default: 'default',
        showWhen: { field: 'match_type', equals: ['mailclass'] },
      },
      {
        key: 'egress_pool',
        label: 'Egress pool',
        type: 'select',
        optionsSource: 'egress-targets',
        noneLabel: 'Choose a VMTA group or a VMTA',
        required: true,
      },
      { key: 'enabled', label: 'Enabled', type: 'checkbox', default: true },
    ],
    writePermission: 'routing:write',
    editable: true,
  },
  blueprints: {
    action: { label: 'Seed defaults', busyLabel: 'Seeding…', path: '/blueprints/seed', permission: 'vmta:write' },
    title: 'Delivery Blueprints',
    description:
      'Base traffic-shaping limits for a receiving domain (the egress-path defaults a new/unknown IP starts from).',
    path: '/blueprints',
    columns: ['name', 'status'],
    fields: [
      { key: 'name', label: 'Name (receiving domain or label)', type: 'text', required: true },
      {
        key: 'status',
        label: 'Status',
        type: 'select',
        default: 'draft',
        options: [
          { label: 'Draft (not applied)', value: 'draft' },
          { label: 'Active', value: 'active' },
        ],
      },
      {
        key: 'content',
        label: 'Shaping limits (JSON)',
        type: 'json',
        placeholder:
          '{\n  "max_message_rate": "100/h",\n  "max_connections": 10,\n  "max_deliveries_per_connection": 50\n}',
      },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  automation: {
    title: 'Shaping Automation',
    description:
      'Traffic-shaping automation (TSA) rules: react to a receiving domain’s responses by suspending or tightening its egress limits.',
    path: '/automation-rules',
    columns: ['name', 'status'],
    fields: [
      { key: 'name', label: 'Name', type: 'text', required: true },
      {
        key: 'status',
        label: 'Status',
        type: 'select',
        default: 'active',
        options: [
          { label: 'Active', value: 'active' },
          { label: 'Disabled', value: 'disabled' },
        ],
      },
      {
        key: 'rule',
        label: 'Automation rule (JSON)',
        type: 'json',
        placeholder:
          '{\n  "domain": "gmail.com",\n  "action": "set_config",\n  "config": { "max_message_rate": "50/h" }\n}',
      },
    ],
    writePermission: 'vmta:write',
    editable: true,
  },
  // US4 deliverability
  dkim: {
    signing: true,
    title: 'DKIM Domains',
    description:
      'Signing domains and selectors. Generate a key or import the one you use already, then publish the TXT record.',
    path: '/dkim-domains',
    columns: ['domain', 'selector', 'enabled', 'txt_record'],
    fields: [
      { key: 'domain', label: 'Domain', type: 'text' },
      { key: 'selector', label: 'Selector', type: 'text', default: 'default' },
      {
        key: 'private_key',
        label: 'Private key to import (optional)',
        type: 'secret-text',
        placeholder: 'RSA in PEM form, without a passphrase. Leave it empty to generate a new key.',
      },
    ],
    writePermission: 'dkim:write',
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
    description:
      'FBL endpoints and domains, with verification status. While Global settings require verification, only complaints from verified loops suppress an address.',
    path: '/feedback-loops',
    columns: ['domain', 'endpoint', 'require_verification', 'verified'],
    fields: [
      { key: 'domain', label: 'Domain', type: 'text' },
      { key: 'endpoint', label: 'Endpoint', type: 'text' },
      { key: 'require_verification', label: 'Require verification', type: 'checkbox' },
    ],
    writePermission: 'suppression:write',
    rowAction: {
      label: 'Verify',
      suffix: 'verify',
      permission: 'suppression:write',
      doneKey: 'verified',
      confirm: 'Mark this loop as verified? Its complaints will then suppress addresses.',
    },
  },
  bounces: {
    paged: true,
    title: 'Bounces',
    description: 'Recent bounces with recipient, classification and the receiver response.',
    path: '/bounces',
    columns: ['recipient', 'domain', 'classification', 'cause', 'response', 'occurred_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  dsn: {
    paged: true,
    title: 'Bounce Actions (DSN)',
    description: 'Delivery status notifications generated for undeliverable mail.',
    path: '/dsn-messages',
    columns: ['recipient', 'classification', 'diagnostic', 'occurred_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  feedbackReports: {
    paged: true,
    title: 'Feedback Reports',
    description: 'ARF complaint reports received from mailbox providers.',
    path: '/feedback-reports',
    columns: ['feedback_type', 'original_rcpt', 'verified', 'occurred_at'],
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  dmarc: {
    paged: true,
    title: 'DMARC Reports',
    description:
      'What receivers report about mail sent in the name of your domains: how much passed DMARC, SPF and DKIM, what they did with it, and which addresses sent it.',
    path: '/dmarc/reports',
    columns: ['received_at', 'org_name', 'domain', 'date_begin', 'policy_p', 'report_id'],
    columnLabels: { org_name: 'Reporter', date_begin: 'Report period', policy_p: 'Policy', report_id: 'Report ID' },
    fields: [],
    writePermission: 'mail:read',
    readOnly: true,
  },
  // US5 inbound
  inboundRoutes: {
    deletable: true,
    title: 'Inbound Routes',
    description:
      'Route inbound mail to a maildir, a forward smarthost, a webhook or a mailbox server (LMTP, for example Dovecot), with optional spam scanning.',
    path: '/inbound-routes',
    columns: ['domain', 'match_kind', 'type', 'destination', 'spam_scan', 'webhook_sign', 'enabled'],
    fields: [
      {
        key: 'match_kind',
        label: 'Match on',
        type: 'select',
        default: 'domain',
        options: [
          { value: 'domain', label: 'Recipient domain' },
          { value: 'address', label: 'Full recipient address (wins over domain)' },
        ],
      },
      {
        key: 'domain',
        label: 'Recipient domain or address to match',
        type: 'text',
        required: true,
        placeholder: 'example.com  (or  user@example.com for an address match)',
      },
      {
        key: 'kind',
        label: 'Delivery',
        type: 'select',
        default: 'maildir',
        options: [
          { value: 'maildir', label: 'Maildir (write to a mailbox path)' },
          { value: 'forward', label: 'Forward (relay to a smarthost)' },
          { value: 'webhook', label: 'Webhook (HTTP POST the raw message)' },
          { value: 'lmtp', label: 'LMTP (mailbox server such as Dovecot: host:port, plain, on a trusted network)' },
        ],
      },
      {
        key: 'destination',
        label: 'Destination',
        type: 'text',
        required: true,
        placeholder:
          'maildir: /var/mail/{{ domain_part }}/{{ local_part }} · forward: relay.internal:25 · webhook: https://app.example.com/inbound · LMTP: mail.internal:24',
      },
      {
        key: 'webhook_sign',
        label: 'Sign webhook POSTs (HMAC-SHA256 → X-Iris-Signature)',
        type: 'checkbox',
        default: false,
        showWhen: { field: 'kind', equals: ['webhook'] },
      },
      {
        key: 'webhook_secret',
        label: 'Signing secret (stored encrypted; leave blank when editing to keep the current one)',
        type: 'password',
        showWhen: { field: 'webhook_sign', equals: ['true'] },
      },
      {
        key: 'spam_scan',
        label: 'Spam scan',
        type: 'select',
        default: 'off',
        options: [
          { value: 'off', label: 'Off' },
          { value: 'tag', label: 'Tag (add headers, always deliver)' },
          { value: 'enforce', label: 'Enforce (reject when spam)' },
        ],
      },
      { key: 'enabled', label: 'Enabled', type: 'checkbox', default: true },
    ],
    writePermission: 'webhook:write',
    editable: true,
    rowAction: {
      label: 'Test connection',
      suffix: 'test',
      permission: 'webhook:write',
      when: row => row.kind === 'lmtp',
      note: ({ ok, greeting, reason }) =>
        ok
          ? { ok: true, text: `The mailbox server answered: ${greeting}` }
          : { ok: false, text: `The mailbox server did not answer: ${reason ?? 'unknown reason'}` },
    },
  },
  rspamd: {
    paged: true,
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
    credentials: true,
    title: 'Inbox Accounts',
    description: 'Seed mailbox accounts (IMAP/POP3) used to measure inbox placement.',
    path: '/monitoring/accounts',
    integration: 'mailbox',
    columns: ['provider', 'protocol', 'host', 'username', 'enabled'],
    fields: [
      { key: 'provider', label: 'Provider', type: 'text' },
      {
        key: 'protocol',
        label: 'Protocol',
        type: 'select',
        default: 'imap',
        options: [
          { label: 'IMAP', value: 'imap' },
          { label: 'POP3', value: 'pop3' },
        ],
      },
      { key: 'host', label: 'Host', type: 'text' },
      { key: 'port', label: 'Port (TLS; POP3 uses 995)', type: 'number', default: 993 },
      { key: 'username', label: 'Email address (also the user name)', type: 'text' },
      { key: 'password', label: 'Password', type: 'password', required: true },
      { key: 'enabled', label: 'Enabled', type: 'checkbox', default: true },
    ],
    writePermission: 'monitoring:write',
    deletable: true,
    rowAction: {
      label: 'Verify',
      suffix: 'verify',
      permission: 'monitoring:write',
      note: ({ verified, reason, simulated }) => {
        if (!verified) return { ok: false, text: `Cannot sign in: ${reason ?? 'unknown reason'}` }
        return {
          ok: true,
          text: simulated ? 'Not checked: mailboxes are simulated.' : 'Signed in successfully.',
        }
      },
    },
  },
  monitoringProbes: {
    paged: true,
    title: 'Inbox Probes',
    description: 'Probe messages sent to seed inboxes, with their inbox-vs-spam placement.',
    path: '/monitoring/probes',
    integration: 'mailbox',
    columns: ['subject', 'status', 'placement', 'reason', 'sent_at'],
    valueLabels: {
      placement: {
        inbox: 'Inbox',
        spam: 'Spam',
        missing: 'Missing: did not arrive within 24 hours',
        unknown: 'Arrived; POP3 cannot tell inbox from spam',
      },
    },
    fields: [
      {
        key: 'account_id',
        label: 'Account',
        type: 'select',
        optionsSource: 'monitoring-accounts',
        noneLabel: 'Choose an account',
        required: true,
      },
      { key: 'subject', label: 'Subject (optional)', type: 'text' },
    ],
    writePermission: 'monitoring:write',
  },
  // US7 operations
  classifications: {
    deletable: true,
    title: 'Subject Classifications',
    description: 'Match rules that classify message subjects, optionally using the LLM.',
    path: '/subject-classifications',
    columns: ['name', 'pattern', 'label', 'use_llm'],
    fields: [
      { key: 'name', label: 'Name', type: 'text', required: true },
      { key: 'pattern', label: 'Pattern', type: 'text' },
      { key: 'label', label: 'Label', type: 'text' },
      { key: 'use_llm', label: 'Use LLM', type: 'checkbox' },
    ],
    writePermission: 'settings:write',
  },
  eventProcessors: {
    deletable: true,
    rowAction: { label: 'Test', suffix: 'test', permission: 'settings:write' },
    title: 'Event Processors',
    description:
      'Outbound event drivers (redis / webhook / greenarrow) and their endpoints. Nothing sends events to them yet.',
    path: '/event-processors',
    integration: 'event_processors',
    columns: ['name', 'driver', 'endpoint', 'enabled'],
    fields: [
      { key: 'name', label: 'Name', type: 'text', required: true },
      { key: 'driver', label: 'Driver (redis/webhook/greenarrow)', type: 'text', default: 'redis' },
      { key: 'endpoint', label: 'Endpoint', type: 'text' },
    ],
    writePermission: 'settings:write',
  },
  retention: {
    title: 'Retention Policies',
    description: 'How long recorded data is kept before it is compressed and deleted.',
    path: '/retention',
    columns: ['table_name', 'compress_after_days', 'drop_after_days'],
    fields: [
      {
        key: 'table_name',
        label: 'Table',
        type: 'select',
        required: true,
        options: [
          { label: 'mail_records — delivery log', value: 'mail_records' },
          { label: 'mail_events — receptions and failed attempts', value: 'mail_events' },
          { label: 'audit_entries — audit log (at least 90 days)', value: 'audit_entries' },
          { label: 'worker_error_logs — worker errors', value: 'worker_error_logs' },
          { label: 'rspamd_filter_results — rspamd scores', value: 'rspamd_filter_results' },
        ],
      },
      {
        key: 'compress_after_days',
        label: 'Compress after (days)',
        type: 'number',
        default: 7,
        placeholder: '1 or more',
      },
      {
        key: 'drop_after_days',
        label: 'Delete after (days)',
        type: 'number',
        default: 90,
        placeholder: '1 to 36500',
      },
    ],
    writePermission: 'settings:write',
    editable: true,
    upsert: true,
    keyField: 'table_name',
    singular: 'retention policy',
  },
  // US8 injection (password is write-only; never shown)
  injectionCredentials: {
    deletable: true,
    credentials: true,
    title: 'Injection API Credentials',
    description: 'GreenArrow-compatible credentials for the injection listener, with recipient caps.',
    path: '/injection-credentials',
    columns: ['name', 'username', 'enabled', 'max_recipients'],
    fields: [
      { key: 'name', label: 'Name', type: 'text', required: true },
      { key: 'username', label: 'Username', type: 'text' },
      { key: 'password', label: 'Password', type: 'password', required: true },
      { key: 'max_recipients', label: 'Max recipients', type: 'number', default: 1000 },
    ],
    writePermission: 'injection:write',
  },
}
