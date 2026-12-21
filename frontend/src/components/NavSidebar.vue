<script setup lang="ts">
import { computed, ref } from 'vue'
import { useAuthStore } from '../stores/auth'

interface NavItem {
  label: string
  to: string
  /** Permission required to see this item; omitted = always visible. */
  permission?: string
}

interface NavGroup {
  title: string
  items: NavItem[]
}

const auth = useAuthStore()

const allGroups: NavGroup[] = [
  {
    title: 'Overview',
    items: [{ label: 'Dashboard', to: '/', permission: 'dashboard:read' }],
  },
  {
    title: 'Sending',
    items: [
      { label: 'Listeners', to: '/outbound/listeners', permission: 'vmta:read' },
      { label: 'VMTAs', to: '/outbound/vmtas', permission: 'vmta:read' },
      { label: 'VMTA Groups', to: '/outbound/groups', permission: 'vmta:read' },
      { label: 'Routing Rules', to: '/outbound/routing', permission: 'routing:read' },
      { label: 'IP Warmup', to: '/outbound/warmup', permission: 'vmta:read' },
      { label: 'Delivery Blueprints', to: '/outbound/blueprints', permission: 'vmta:read' },
      { label: 'Shaping Automation', to: '/outbound/automation', permission: 'vmta:read' },
      { label: 'KumoMTA Config', to: '/operations/kumo-config', permission: 'vmta:read' },
    ],
  },
  {
    title: 'Monitoring',
    items: [
      { label: 'Mail Logs', to: '/operations/mail-logs', permission: 'mail:read' },
      { label: 'Bounces', to: '/operations/bounces', permission: 'mail:read' },
      { label: 'Bounce Actions', to: '/operations/dsn', permission: 'mail:read' },
      { label: 'Feedback', to: '/operations/feedback-reports', permission: 'mail:read' },
      { label: 'DMARC Reports', to: '/operations/dmarc', permission: 'mail:read' },
      { label: 'Worker Errors', to: '/operations/worker-errors', permission: 'worker-logs:read' },
    ],
  },
  {
    title: 'Deliverability',
    items: [
      { label: 'DKIM Domains', to: '/domain-safety/dkim', permission: 'dkim:read' },
      { label: 'Suppressions', to: '/domain-safety/suppressions', permission: 'suppression:read' },
      { label: 'TLS Policy', to: '/domain-safety/tls', permission: 'dkim:read' },
      { label: 'Feedback Loops', to: '/operations/feedback-loops', permission: 'suppression:read' },
      { label: 'Domain Readiness', to: '/domain-safety/domain-check', permission: 'dkim:read' },
    ],
  },
  {
    title: 'Inbound',
    items: [
      { label: 'Inbound Routes', to: '/inbound/routes', permission: 'webhook:read' },
      { label: 'Rspamd Results', to: '/inbound/rspamd', permission: 'rspamd:read' },
      { label: 'Inbox Accounts', to: '/monitoring/accounts', permission: 'monitoring:read' },
      { label: 'Inbox Probes', to: '/monitoring/probes', permission: 'monitoring:read' },
    ],
  },
  {
    title: 'Operations',
    items: [
      { label: 'Operations Console', to: '/operations/console', permission: 'settings:read' },
      { label: 'Cluster Health', to: '/operations/cluster', permission: 'cluster:read' },
      { label: 'Subject Classifications', to: '/operations/classifications', permission: 'settings:read' },
      { label: 'Event Processors', to: '/operations/event-processors', permission: 'settings:read' },
      { label: 'TLS Certificates', to: '/operations/certificates', permission: 'settings:read' },
      { label: 'Retention', to: '/operations/retention', permission: 'settings:read' },
    ],
  },
  {
    title: 'Access & Security',
    items: [
      { label: 'Injection API', to: '/security/injection', permission: 'injection:read' },
      { label: 'Users', to: '/security/users', permission: 'user:read' },
      { label: 'MFA & Permissions', to: '/security/mfa' },
      { label: 'Audit Log', to: '/security/audit', permission: 'audit:read' },
    ],
  },
]

const filter = ref('')

// Presentation only: the server still enforces RBAC on every request.
const groups = computed<NavGroup[]>(() => {
  const q = filter.value.trim().toLowerCase()
  return allGroups
    .map((g) => ({
      title: g.title,
      items: g.items.filter(
        (item) =>
          (item.permission === undefined || auth.can(item.permission)) &&
          (q === '' || item.label.toLowerCase().includes(q) || g.title.toLowerCase().includes(q)),
      ),
    }))
    .filter((g) => g.items.length > 0)
})
</script>

<template>
  <nav class="nav">
    <div class="nav-brand">
      <span class="brand-mark">I</span>
      <span class="brand-text">
        <span class="brand-name">Iris</span>
        <span class="brand-sub">KumoMTA Admin</span>
      </span>
    </div>
    <div class="nav-filter">
      <input v-model="filter" type="search" placeholder="Search pages…" aria-label="Search navigation" />
    </div>
    <div class="nav-scroll">
      <div v-for="group in groups" :key="group.title" class="nav-group">
        <p class="nav-group-title">{{ group.title }}</p>
        <router-link
          v-for="item in group.items"
          :key="item.to"
          :to="item.to"
          class="nav-link"
          active-class="is-active"
          :exact-active-class="item.to === '/' ? 'is-active' : ''"
        >
          {{ item.label }}
        </router-link>
      </div>
      <p v-if="groups.length === 0" class="nav-empty">No pages match “{{ filter }}”.</p>
    </div>
  </nav>
</template>

<style scoped>
.nav {
  width: 16.25rem;
  flex-shrink: 0;
  background: var(--color-surface);
  border-right: 1px solid var(--color-line);
  display: flex;
  flex-direction: column;
  height: 100vh;
  position: sticky;
  top: 0;
}

/* Brand header — violet mark + product name, inside the drawer (Vuexy). */
.nav-brand {
  display: flex;
  align-items: center;
  gap: 0.6rem;
  padding: 1rem 1rem 0.85rem;
}
.brand-mark {
  width: 1.75rem;
  height: 1.75rem;
  display: grid;
  place-items: center;
  border-radius: 0.4rem;
  background: var(--color-brand-600);
  color: #fff;
  font-weight: 700;
  font-size: 0.9rem;
}
.brand-text {
  display: flex;
  flex-direction: column;
  line-height: 1.15;
}
.brand-name {
  font-size: 0.95rem;
  font-weight: 700;
  color: var(--color-ink);
}
.brand-sub {
  font-size: 0.65rem;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--color-ink-faint);
}

.nav-filter {
  padding: 0.25rem 0.75rem 0.5rem;
}
.nav-filter input {
  font-size: 0.8125rem;
  padding: 0.4rem 0.6rem;
}
.nav-empty {
  padding: 0.5rem 0.75rem;
  font-size: 0.8125rem;
  color: var(--color-ink-faint);
}
.nav-scroll {
  flex: 1;
  overflow-y: auto;
  padding: 0.25rem 0.6rem 1rem;
}

.nav-group {
  margin-bottom: 1.1rem;
}
.nav-group-title {
  margin: 0 0 0.35rem;
  padding: 0 0.75rem;
  font-size: 0.7rem;
  font-weight: 600;
  color: var(--color-ink-faint);
}

/* Vuexy pill rows: rounded, tonal violet fill + violet text when active. */
.nav-link {
  display: block;
  padding: 0.5rem 0.75rem;
  margin-bottom: 0.15rem;
  border-radius: 0.5rem;
  font-size: 0.8125rem;
  font-weight: 500;
  color: var(--color-ink-soft);
  text-decoration: none;
  transition:
    background 0.1s ease,
    color 0.1s ease;
}
.nav-link:hover {
  background: rgba(225, 222, 245, 0.06);
  color: var(--color-ink);
  text-decoration: none;
}
.nav-link.is-active {
  background: var(--color-brand-50);
  color: var(--color-brand-300);
  font-weight: 600;
}

@media (max-width: 640px) {
  .nav {
    width: 100%;
    position: static;
    height: auto;
    border-right: none;
    border-bottom: 1px solid var(--color-line);
  }
}
</style>
