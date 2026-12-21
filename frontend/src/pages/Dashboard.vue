<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { apiFetch, ApiError } from '../services/http'
import { useAuthStore } from '../stores/auth'
import PageHeader from '../components/PageHeader.vue'

interface Summary {
  total_messages: number
  bounces: number
  suppressions: number
  probes: number
}

const auth = useAuthStore()
const summary = ref<Summary | null>(null)
const error = ref('')

onMounted(async () => {
  try {
    const reply = await apiFetch<{ data: Summary }>('/dashboard/summary')
    summary.value = reply.data
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Failed to load dashboard'
  }
})

const tiles: { key: keyof Summary; label: string; glyph: string; tone: string }[] = [
  { key: 'total_messages', label: 'Messages', glyph: '✉', tone: 'primary' },
  { key: 'bounces', label: 'Bounces', glyph: '↩', tone: 'danger' },
  { key: 'suppressions', label: 'Suppressions', glyph: '⊘', tone: 'warn' },
  { key: 'probes', label: 'Inbox Probes', glyph: '◎', tone: 'info' },
]

interface Shortcut {
  title: string
  desc: string
  to: string
  glyph: string
  permission?: string
}

const allShortcuts: Shortcut[] = [
  { glyph: '↗', title: 'Sending', desc: 'VMTAs, groups and routing rules', to: '/outbound/vmtas', permission: 'vmta:read' },
  { glyph: '⚙', title: 'KumoMTA Config', desc: 'Preview and apply the generated policy', to: '/operations/kumo-config', permission: 'vmta:read' },
  { glyph: '✉', title: 'Mail Logs', desc: 'Live delivery, bounce and feedback events', to: '/operations/mail-logs', permission: 'mail:read' },
  { glyph: '✓', title: 'Deliverability', desc: 'DKIM, suppressions and domain readiness', to: '/domain-safety/dkim', permission: 'dkim:read' },
  { glyph: '⤵', title: 'Inbound Routes', desc: 'Maildir, forward and webhook routing', to: '/inbound/routes', permission: 'webhook:read' },
  { glyph: '◎', title: 'Inbox Monitoring', desc: 'Seed accounts and placement probes', to: '/monitoring/accounts', permission: 'monitoring:read' },
  { glyph: '⚡', title: 'Operations', desc: 'Global settings, queues and tools', to: '/operations/console', permission: 'settings:read' },
  { glyph: '◆', title: 'Users & Access', desc: 'Accounts, roles and the audit log', to: '/security/users', permission: 'user:read' },
]

const shortcuts = computed(() =>
  allShortcuts.filter((s) => s.permission === undefined || auth.can(s.permission)),
)
</script>

<template>
  <section>
    <PageHeader
      title="Dashboard"
      description="A snapshot of mail activity, and quick access to every area of the control plane."
    />

    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <div v-if="summary" class="tiles">
      <div v-for="t in tiles" :key="t.key" class="tile card">
        <div class="tile-text">
          <span class="label">{{ t.label }}</span>
          <span class="value">{{ summary[t.key].toLocaleString() }}</span>
        </div>
        <span class="avatar" :class="`tone-${t.tone}`">{{ t.glyph }}</span>
      </div>
    </div>
    <p v-else-if="!error" class="loading">Loading summary…</p>

    <h3 class="section-title">Jump to</h3>
    <div class="shortcuts">
      <router-link v-for="s in shortcuts" :key="s.to" :to="s.to" class="shortcut card">
        <span class="glyph">{{ s.glyph }}</span>
        <span class="shortcut-text">
          <span class="shortcut-title">{{ s.title }}</span>
          <span class="shortcut-desc">{{ s.desc }}</span>
        </span>
      </router-link>
    </div>
  </section>
</template>

<style scoped>
/* Vuexy KPI tiles: label + headline number, with a tonal icon avatar. */
.tiles {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(13rem, 1fr));
  gap: 1rem;
}
.tile {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
  padding: 1.25rem 1.4rem;
}
.tile-text {
  display: grid;
  gap: 0.25rem;
  min-width: 0;
}
.label {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
  font-weight: 500;
}
.value {
  font-size: 1.75rem;
  font-weight: 700;
  letter-spacing: -0.01em;
  line-height: 1.1;
  color: var(--color-ink);
  font-variant-numeric: tabular-nums;
}
.avatar {
  flex-shrink: 0;
  width: 2.65rem;
  height: 2.65rem;
  display: grid;
  place-items: center;
  border-radius: 0.5rem;
  font-size: 1.25rem;
}
.tone-primary {
  background: rgba(115, 103, 240, 0.16);
  color: var(--color-brand-300);
}
.tone-danger {
  background: rgba(255, 76, 81, 0.16);
  color: var(--color-danger);
}
.tone-warn {
  background: rgba(255, 159, 67, 0.16);
  color: var(--color-warn);
}
.tone-info {
  background: rgba(0, 186, 209, 0.16);
  color: var(--color-info);
}
.loading {
  color: var(--color-ink-faint);
  font-size: 0.875rem;
}

.section-title {
  margin: 2.1rem 0 0.9rem;
}
.shortcuts {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(16rem, 1fr));
  gap: 0.85rem;
}
.shortcut {
  display: flex;
  align-items: center;
  gap: 0.85rem;
  padding: 1rem 1.2rem;
  text-decoration: none;
  color: inherit;
  transition: background 0.12s ease;
}
.shortcut:hover {
  background: rgba(225, 222, 245, 0.05);
  text-decoration: none;
}
.glyph {
  flex-shrink: 0;
  width: 2.4rem;
  height: 2.4rem;
  display: grid;
  place-items: center;
  border-radius: 0.5rem;
  background: rgba(115, 103, 240, 0.16);
  color: var(--color-brand-300);
  font-size: 1.1rem;
}
.shortcut-text {
  display: grid;
  gap: 0.15rem;
  flex: 1;
  min-width: 0;
}
.shortcut-title {
  font-weight: 600;
  font-size: 0.9375rem;
}
.shortcut-desc {
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
}
</style>
