export interface NavigationTab {
  label: string
  legacyLabel: string
  path: string
  permission?: string
  section?: string
  sectionPermission?: string
}

interface Destination {
  label: string
  tabs: NavigationTab[]
}

interface NavigationGroup {
  label: string
  icon: string
  destinations: Destination[]
}

// Keep paths aligned with the legacy bookmarks in spec 043.
const groups: NavigationGroup[] = [
  { label: "Monitor", icon: "monitoring", destinations: [
    { label: "Dashboard", tabs: [
      { label: "Overview", legacyLabel: "Dashboard", path: "/", permission: "dashboard:read" },
    ] },
    { label: "Messages", tabs: [
      { label: "Search", legacyLabel: "Message Search", path: "/operations/messages", permission: "mail:read" },
      { label: "Live events", legacyLabel: "Mail Logs", path: "/operations/mail-logs", permission: "mail:read" },
    ] },
    { label: "Queues", tabs: [
      { label: "Queue list", legacyLabel: "Queues", path: "/operations/queues", permission: "queue:read" },
    ] },
    { label: "Alerts", tabs: [
      { label: "Incidents", legacyLabel: "Alerts", path: "/operations/alerts", permission: "alerts:read" },
      { label: "Silences", legacyLabel: "Alerts", path: "/operations/alerts", permission: "alerts:read", section: "silences" },
      { label: "Rules", legacyLabel: "Alert Rules", path: "/operations/alert-rules", permission: "alerts:read" },
      { label: "Channels", legacyLabel: "Notifications", path: "/operations/notifications", permission: "settings:read" },
    ] },
    { label: "Provider analytics", tabs: [
      { label: "By provider", legacyLabel: "Providers", path: "/providers", permission: "dashboard:read" },
    ] },
  ] },
  { label: "Deliverability", icon: "deliverability", destinations: [
    { label: "Sending domains", tabs: [
      { label: "Domains", legacyLabel: "Add Sending Domain", path: "/domain-safety/onboarding", permission: "dkim:read" },
      { label: "Health", legacyLabel: "Domain Health", path: "/domain-safety/health", permission: "dkim:read" },
      { label: "DKIM keys", legacyLabel: "DKIM Domains", path: "/domain-safety/dkim", permission: "dkim:read" },
      { label: "DNS checks", legacyLabel: "Domain Readiness", path: "/domain-safety/domain-check", permission: "dkim:read" },
      { label: "DMARC reports", legacyLabel: "DMARC Reports", path: "/operations/dmarc", permission: "mail:read" },
    ] },
    { label: "Bounces & suppressions", tabs: [
      { label: "Bounces", legacyLabel: "Bounces", path: "/operations/bounces", permission: "mail:read" },
      { label: "Suppressed addresses", legacyLabel: "Suppressions", path: "/domain-safety/suppressions", permission: "suppression:read" },
      { label: "Classification rules", legacyLabel: "Bounce Rules", path: "/operations/bounce-rules", permission: "suppression:read" },
      { label: "Suppression policy", legacyLabel: "Suppression Causes", path: "/operations/suppression-causes", permission: "suppression:read" },
      { label: "DSN reports", legacyLabel: "Bounce Actions", path: "/operations/dsn", permission: "mail:read" },
    ] },
    { label: "Complaints", tabs: [
      { label: "Reports", legacyLabel: "Feedback", path: "/operations/feedback-reports", permission: "mail:read" },
      { label: "Feedback loops", legacyLabel: "Feedback Loops", path: "/operations/feedback-loops", permission: "suppression:read" },
    ] },
    { label: "Inbox placement", tabs: [
      { label: "Probe results", legacyLabel: "Inbox Probes", path: "/monitoring/probes", permission: "monitoring:read" },
      { label: "Test accounts", legacyLabel: "Inbox Accounts", path: "/monitoring/accounts", permission: "monitoring:read" },
    ] },
  ] },
  { label: "Mail flow", icon: "sending", destinations: [
    { label: "VMTAs & IPs", tabs: [
      { label: "VMTAs", legacyLabel: "VMTAs", path: "/outbound/vmtas", permission: "vmta:read" },
      { label: "Groups", legacyLabel: "VMTA Groups", path: "/outbound/groups", permission: "vmta:read" },
      { label: "IP health", legacyLabel: "Sending IPs", path: "/outbound/sending-ips", permission: "vmta:read" },
      { label: "Warm-up", legacyLabel: "IP Warmup", path: "/outbound/warmup", permission: "vmta:read" },
    ] },
    { label: "Routing", tabs: [
      { label: "Rules", legacyLabel: "Routing Rules", path: "/outbound/routing", permission: "routing:read" },
      { label: "Simulator", legacyLabel: "Policy Simulator", path: "/tools/simulator", permission: "routing:read" },
    ] },
    { label: "Delivery policy", tabs: [
      { label: "Blueprints", legacyLabel: "Delivery Blueprints", path: "/outbound/blueprints", permission: "vmta:read" },
      { label: "Shaping", legacyLabel: "Shaping Automation", path: "/outbound/automation", permission: "vmta:read" },
      { label: "Outbound TLS", legacyLabel: "TLS Policy", path: "/domain-safety/tls", permission: "dkim:read" },
    ] },
    { label: "Inbound mail", tabs: [
      { label: "Routes", legacyLabel: "Inbound Routes", path: "/inbound/routes", permission: "webhook:read" },
      { label: "Spam results", legacyLabel: "Rspamd Results", path: "/inbound/rspamd", permission: "rspamd:read" },
    ] },
    { label: "Listeners & TLS", tabs: [
      { label: "Listeners", legacyLabel: "Listeners", path: "/outbound/listeners", permission: "vmta:read" },
      { label: "Certificates", legacyLabel: "TLS Certificates", path: "/operations/certificates", permission: "settings:read" },
    ] },
    { label: "Injection credentials", tabs: [
      { label: "Credentials", legacyLabel: "Injection API", path: "/security/injection", permission: "injection:read" },
    ] },
  ] },
  { label: "Operations", icon: "operations", destinations: [
    { label: "Cluster", tabs: [
      { label: "Nodes", legacyLabel: "Cluster Health", path: "/operations/cluster", permission: "cluster:read" },
      { label: "Services", legacyLabel: "Cluster Health", path: "/operations/cluster", permission: "cluster:read", section: "services" },
      { label: "Database", legacyLabel: "Cluster Health", path: "/operations/cluster", permission: "cluster:read", section: "database" },
      { label: "Valkey", legacyLabel: "Cluster Health", path: "/operations/cluster", permission: "cluster:read", section: "valkey" },
      { label: "Event buffer", legacyLabel: "Cluster Health", path: "/operations/cluster", permission: "cluster:read", section: "event-buffer" },
      { label: "Proxy routes", legacyLabel: "Cluster Health", path: "/operations/cluster", permission: "cluster:read", section: "proxy-routes" },
    ] },
    { label: "Workers", tabs: [
      { label: "Status & errors", legacyLabel: "Workers", path: "/operations/workers", permission: "worker-logs:read" },
    ] },
    { label: "Configuration", tabs: [
      { label: "Review & apply", legacyLabel: "KumoMTA Config", path: "/operations/kumo-config", permission: "vmta:read" },
      { label: "Deployments", legacyLabel: "KumoMTA Config", path: "/operations/kumo-config", permission: "vmta:read", section: "deployments", sectionPermission: "cluster:read" },
      { label: "History", legacyLabel: "Config History", path: "/operations/config-history", permission: "vmta:read" },
    ] },
    { label: "Diagnostics", tabs: [
      { label: "Self test", legacyLabel: "Self Test", path: "/tools/self-test", permission: "tools:read" },
      { label: "Diagnose sender", legacyLabel: "Operations Console", path: "/operations/console", permission: "settings:read", section: "diagnose-sender" },
      { label: "Blocklist lookup", legacyLabel: "Operations Console", path: "/operations/console", permission: "settings:read", section: "blocklist-lookup", sectionPermission: "dashboard:read" },
    ] },
  ] },
  { label: "Administration", icon: "security", destinations: [
    { label: "Global settings", tabs: [
      { label: "Mail settings", legacyLabel: "Operations Console", path: "/operations/console", permission: "settings:read" },
      { label: "System monitor", legacyLabel: "Operations Console", path: "/operations/console", permission: "settings:read", section: "system-monitor" },
    ] },
    { label: "Data & events", tabs: [
      { label: "Subject classification", legacyLabel: "Subject Classifications", path: "/operations/classifications", permission: "settings:read" },
      { label: "Event processors", legacyLabel: "Event Processors", path: "/operations/event-processors", permission: "settings:read" },
      { label: "Retention", legacyLabel: "Retention", path: "/operations/retention", permission: "settings:read" },
    ] },
    { label: "Users", tabs: [
      { label: "User management", legacyLabel: "Users", path: "/security/users", permission: "user:read" },
    ] },
    { label: "Audit log", tabs: [
      { label: "Activity", legacyLabel: "Audit Log", path: "/security/audit", permission: "audit:read" },
    ] },
    { label: "My account", tabs: [
      { label: "Password & MFA", legacyLabel: "Password, MFA & Permissions", path: "/security/mfa" },
      { label: "Permissions", legacyLabel: "Password, MFA & Permissions", path: "/security/mfa", section: "permissions" },
      { label: "API keys", legacyLabel: "API Keys", path: "/security/api-keys" },
    ] },
  ] },
]

type Can = (permission: string) => boolean

export function tabAllowed(tab: NavigationTab, can: Can): boolean {
  return (!tab.permission || can(tab.permission)) &&
    (!tab.sectionPermission || can(tab.sectionPermission))
}

function matches(path: string, base: string): boolean {
  return path === base || (base !== '/' && path.startsWith(base + '/'))
}

export function destinationFor(path: string, section?: unknown): Destination | undefined {
  const candidates = groups.flatMap(group => group.destinations)
    .filter(destination => destination.tabs.some(tab => matches(path, tab.path)))
  return candidates.find(destination => destination.tabs.some(tab =>
    matches(path, tab.path) && tab.section === section)) ?? candidates[0]
}

export function tabFor(destination: Destination, path: string, section?: unknown): NavigationTab | undefined {
  const candidates = destination.tabs.filter(tab => matches(path, tab.path))
  return candidates.find(tab => tab.section === section) ??
    candidates.find(tab => !tab.section)
}

export function routeAllowed(path: string, can: Can, section?: unknown): boolean {
  const destination = destinationFor(path, section)
  const tab = destination && tabFor(destination, path, section)
  return !tab || tabAllowed(tab, can)
}

export function tabLocation(tab: NavigationTab) {
  return { path: tab.path, query: tab.section ? { view: tab.section } : {} }
}

export function navigationFor(can: Can, search = ''): NavigationGroup[] {
  const query = search.trim().toLowerCase()
  return groups.flatMap(group => {
    const destinations = group.destinations.flatMap(destination => {
      const tabs = destination.tabs.filter(tab => tabAllowed(tab, can) &&
        (!query || [group.label, destination.label, tab.label, tab.legacyLabel].some(
          label => label.toLowerCase().includes(query),
        )))
      return tabs.length ? [{ ...destination, tabs }] : []
    })
    return destinations.length ? [{ ...group, destinations }] : []
  })
}
