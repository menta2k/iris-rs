# Navigation compatibility matrix

The owner sees five groups and 24 destinations. The 49 existing links remain addressable. Repeated paths below select subsections through a validated view parameter. Preserve a bare path as the original entry point. In 043 mount existing pages in the shared navigation and use named anchors to reach subsections. Specialized views replace these incrementally in 044–047. Later noncritical redesigns are outside this scope.

| Group | Destination | Tab or section | Existing label | Legacy path | Current menu permission |
| --- | --- | --- | --- | --- | --- |
| Monitor | Dashboard | Overview | Dashboard | `/` | `dashboard:read` |
| Monitor | Messages | Search | Message Search | `/operations/messages` | `mail:read` |
| Monitor | Messages | Live events | Mail Logs | `/operations/mail-logs` | `mail:read` |
| Monitor | Queues | Queue list | Queues | `/operations/queues` | `queue:read` |
| Monitor | Alerts | Incidents | Alerts | `/operations/alerts` | `alerts:read` |
| Monitor | Alerts | Silences | Alerts | `/operations/alerts` | `alerts:read` |
| Monitor | Alerts | Rules | Alert Rules | `/operations/alert-rules` | `alerts:read` |
| Monitor | Alerts | Channels | Notifications | `/operations/notifications` | `settings:read` |
| Monitor | Provider analytics | By provider | Providers | `/providers` | `dashboard:read` |
| Deliverability | Sending domains | Health | Domain Health | `/domain-safety/health` | `dkim:read` |
| Deliverability | Sending domains | Setup | Add Sending Domain | `/domain-safety/onboarding` | `dkim:read` |
| Deliverability | Sending domains | DKIM keys | DKIM Domains | `/domain-safety/dkim` | `dkim:read` |
| Deliverability | Sending domains | DNS checks | Domain Readiness | `/domain-safety/domain-check` | `dkim:read` |
| Deliverability | Sending domains | DMARC reports | DMARC Reports | `/operations/dmarc` | `mail:read` |
| Deliverability | Bounces & suppressions | Bounces | Bounces | `/operations/bounces` | `mail:read` |
| Deliverability | Bounces & suppressions | Suppressed addresses | Suppressions | `/domain-safety/suppressions` | `suppression:read` |
| Deliverability | Bounces & suppressions | Classification rules | Bounce Rules | `/operations/bounce-rules` | `suppression:read` |
| Deliverability | Bounces & suppressions | Suppression policy | Suppression Causes | `/operations/suppression-causes` | `suppression:read` |
| Deliverability | Bounces & suppressions | DSN reports | Bounce Actions | `/operations/dsn` | `mail:read` |
| Deliverability | Complaints | Reports | Feedback | `/operations/feedback-reports` | `mail:read` |
| Deliverability | Complaints | Feedback loops | Feedback Loops | `/operations/feedback-loops` | `suppression:read` |
| Deliverability | Inbox placement | Probe results | Inbox Probes | `/monitoring/probes` | `monitoring:read` |
| Deliverability | Inbox placement | Test accounts | Inbox Accounts | `/monitoring/accounts` | `monitoring:read` |
| Mail flow | VMTAs & IPs | VMTAs | VMTAs | `/outbound/vmtas` | `vmta:read` |
| Mail flow | VMTAs & IPs | Groups | VMTA Groups | `/outbound/groups` | `vmta:read` |
| Mail flow | VMTAs & IPs | IP health | Sending IPs | `/outbound/sending-ips` | `vmta:read` |
| Mail flow | VMTAs & IPs | Warm-up | IP Warmup | `/outbound/warmup` | `vmta:read` |
| Mail flow | Routing | Rules | Routing Rules | `/outbound/routing` | `routing:read` |
| Mail flow | Routing | Simulator | Policy Simulator | `/tools/simulator` | `routing:read` |
| Mail flow | Delivery policy | Blueprints | Delivery Blueprints | `/outbound/blueprints` | `vmta:read` |
| Mail flow | Delivery policy | Shaping | Shaping Automation | `/outbound/automation` | `vmta:read` |
| Mail flow | Delivery policy | Outbound TLS | TLS Policy | `/domain-safety/tls` | `dkim:read` |
| Mail flow | Inbound mail | Routes | Inbound Routes | `/inbound/routes` | `webhook:read` |
| Mail flow | Inbound mail | Spam results | Rspamd Results | `/inbound/rspamd` | `rspamd:read` |
| Mail flow | Listeners & TLS | Listeners | Listeners | `/outbound/listeners` | `vmta:read` |
| Mail flow | Listeners & TLS | Certificates | TLS Certificates | `/operations/certificates` | `settings:read` |
| Mail flow | Injection credentials | Credentials | Injection API | `/security/injection` | `injection:read` |
| Operations | Cluster | Nodes | Cluster Health | `/operations/cluster` | `cluster:read` |
| Operations | Cluster | Services | Cluster Health | `/operations/cluster` | `cluster:read` |
| Operations | Cluster | Database | Cluster Health | `/operations/cluster` | `cluster:read` |
| Operations | Cluster | Valkey | Cluster Health | `/operations/cluster` | `cluster:read` |
| Operations | Cluster | Event buffer | Cluster Health | `/operations/cluster` | `cluster:read` |
| Operations | Cluster | Proxy routes | Cluster Health | `/operations/cluster` | `cluster:read` |
| Operations | Workers | Status & errors | Workers | `/operations/workers` | `worker-logs:read` |
| Operations | Configuration | Review & apply | KumoMTA Config | `/operations/kumo-config` | `vmta:read` |
| Operations | Configuration | Deployments | KumoMTA Config | `/operations/kumo-config` | `vmta:read` |
| Operations | Configuration | History | Config History | `/operations/config-history` | `vmta:read` |
| Operations | Diagnostics | Self test | Self Test | `/tools/self-test` | `tools:read` |
| Operations | Diagnostics | Diagnose sender | Operations Console | `/operations/console` | `settings:read` |
| Operations | Diagnostics | Blocklist lookup | Operations Console | `/operations/console` | `settings:read` |
| Administration | Global settings | Mail settings | Operations Console | `/operations/console` | `settings:read` |
| Administration | Global settings | System monitor | Operations Console | `/operations/console` | `settings:read` |
| Administration | Data & events | Subject classification | Subject Classifications | `/operations/classifications` | `settings:read` |
| Administration | Data & events | Event processors | Event Processors | `/operations/event-processors` | `settings:read` |
| Administration | Data & events | Retention | Retention | `/operations/retention` | `settings:read` |
| Administration | Users | User management | Users | `/security/users` | `user:read` |
| Administration | Audit log | Activity | Audit Log | `/security/audit` | `audit:read` |
| Administration | My account | Password & MFA | Password, MFA & Permissions | `/security/mfa` | `signed-in` |
| Administration | My account | Permissions | Password, MFA & Permissions | `/security/mfa` | `signed-in` |
| Administration | My account | API keys | API Keys | `/security/api-keys` | `signed-in` |

## Access and location

The last column describes current visibility only. Derive action access from existing server rules. A shared section such as DeploymentPanel must also honor cluster permissions. Keep queue shortcuts, manual key creation and all current settings reachable. A reports-only user can enter DMARC without DKIM access. A user with only notification settings sees Channels without incident data. Keep API keys accessible to authenticated users.

Preserve /operations/worker-errors redirection, public login, and nested message, incident, sending IP and setup paths. Use stable tab slugs in the view query only for repeated paths. On a shared old page retain all previously visible controls until its replacement has parity. Search legacy labels, new labels and section names. On mobile keep tabs scrollable with the current item in view.

## Contextual link acceptance matrix

| Source value | Destination | Safe behavior |
| --- | --- | --- |
| Recipient | Messages search with recipient | Preserve case and encode special characters |
| Message | Investigation by stored ID | Keep raw event if unlinked |
| Sending IP | Sending IP detail by VMTA ID | Offer a choice if shared |
| VMTA | Identity detail | Show retired names without relinking by guess |
| Sending domain | Selected domain health | Keep recipient domains distinct |
| Provider | Provider analytics | Retain period |
| Rule | Selected routing rule | Filter by exact name when historical ID is unavailable |
| Version | Config History with version query | Mark pruned versions unavailable |
| Queue | Node and domain scoped queue | Indicate stale snapshots |
| Incident | Alerts detail by incident ID | Preserve list filters |
| Suppression cause | Selected cause policy | Keep unknown causes read-only |
| Node | Cluster with selected node | Retain warnings on all sections |

For each row verify authorized, denied, missing, browser Back and keyboard-only behavior. Do not fetch a hidden destination merely to decide whether to render a link. Use plain text when a link would disclose restricted data.
