<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { apiFetch, ApiError } from '../services/http'
import { useAuthStore } from '../stores/auth'
import PageHeader from '../components/PageHeader.vue'
import DashboardStats from '../components/DashboardStats.vue'
import TopProviders from '../components/TopProviders.vue'

interface Summary {
  total_messages: number
  bounces: number
  suppressions: number
  probes: number
  workers_healthy: boolean
  /** Set while older mail is still being counted. */
  counted_from?: string | null
}

interface ClusterNode {
  healthy: boolean
}
interface ConfigNode {
  config_state: string
}
interface ClusterStatus {
  enabled: boolean
  leader_id: string | null
  has_quorum: boolean
  term: number
  nodes: ClusterNode[]
  config_nodes?: ConfigNode[]
  published_epoch?: number
}

interface QueueInfo {
  name: string
  messages: number
  status: string
}

const auth = useAuthStore()
const summary = ref<Summary | null>(null)
const cluster = ref<ClusterStatus | null>(null)
/** Total messages across all MTA queues; null while unknown/unavailable. */
const queued = ref<number | null>(null)
const activeQueues = ref(0)
const error = ref('')

onMounted(async () => {
  try {
    const reply = await apiFetch<{ data: Summary }>('/dashboard/summary')
    summary.value = reply.data
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Failed to load dashboard'
  }
  // Queue depth is best-effort: needs queue:read and a reachable MTA. Hide the
  // tile rather than fail the dashboard when either is missing.
  if (auth.can('queue:read')) {
    try {
      const reply = await apiFetch<{ data: QueueInfo[] }>('/queues')
      queued.value = reply.data.reduce((sum, q) => sum + q.messages, 0)
      activeQueues.value = reply.data.filter((q) => q.status === 'active').length
    } catch {
      queued.value = null
    }
  }
  // Cluster health is best-effort: hide the panel if it's unavailable or the
  // user can't read it, without failing the rest of the dashboard.
  try {
    const reply = await apiFetch<{ data: ClusterStatus }>('/cluster/status')
    cluster.value = reply.data
  } catch {
    cluster.value = null
  }
})

const healthyNodes = computed(() => cluster.value?.nodes.filter((n) => n.healthy).length ?? 0)
const totalNodes = computed(() => cluster.value?.nodes.length ?? 0)
const inSyncNodes = computed(
  () => cluster.value?.config_nodes?.filter((n) => n.config_state === 'in_sync').length ?? 0,
)
const totalConfigNodes = computed(() => cluster.value?.config_nodes?.length ?? 0)
const configDrift = computed(
  () => totalConfigNodes.value > 0 && inSyncNodes.value < totalConfigNodes.value,
)

const tiles: { key: Exclude<keyof Summary, 'workers_healthy' | 'counted_from'>; label: string; glyph: string; tone: string }[] = [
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

    <p v-if="summary && !summary.workers_healthy" class="worker-warning" role="alert">
      Background processing has a problem. New deliveries, bounces and suppressions may be missing.
      <router-link v-if="auth.can('worker-logs:read')" to="/operations/workers">Open Workers</router-link>
    </p>

    <div v-if="summary" class="tiles">
      <div v-for="t in tiles" :key="t.key" class="tile card">
        <div class="tile-text">
          <span class="label">{{ t.label }}</span>
          <span class="value">{{ summary[t.key].toLocaleString() }}</span>
        </div>
        <span class="avatar" :class="`tone-${t.tone}`">{{ t.glyph }}</span>
      </div>
      <router-link v-if="queued !== null" to="/operations/console" class="tile card queue-tile">
        <div class="tile-text">
          <span class="label">Queued now</span>
          <span class="value">{{ queued.toLocaleString() }}</span>
          <span class="sub">{{ activeQueues }} active queue{{ activeQueues === 1 ? '' : 's' }}</span>
        </div>
        <span class="avatar tone-success">⧗</span>
      </router-link>
    </div>
    <p v-else-if="!error" class="loading">Loading summary…</p>
    <p v-if="summary?.counted_from" class="loading" role="status">
      Older mail is still being counted. The numbers are complete since
      {{ new Date(summary.counted_from).toLocaleString() }}.
    </p>

    <h3 class="section-title">Statistics</h3>
    <TopProviders />
    <DashboardStats />

    <template v-if="cluster">
      <h3 class="section-title">Cluster</h3>
      <router-link to="/operations/cluster" class="cluster card">
        <template v-if="cluster.enabled">
          <div class="c-stat">
            <span class="label">Leader</span>
            <span class="value mono">{{ cluster.leader_id ?? '—' }}</span>
          </div>
          <div class="c-stat">
            <span class="label">Quorum</span>
            <span :class="['badge', cluster.has_quorum ? 'badge-ok' : 'badge-bad']">
              {{ cluster.has_quorum ? 'present' : 'lost' }}
            </span>
          </div>
          <div class="c-stat">
            <span class="label">Nodes healthy</span>
            <span :class="['badge', healthyNodes === totalNodes ? 'badge-ok' : 'badge-warn']">
              {{ healthyNodes }}/{{ totalNodes }}
            </span>
          </div>
          <div v-if="totalConfigNodes" class="c-stat">
            <span class="label">Config in sync</span>
            <span :class="['badge', configDrift ? 'badge-warn' : 'badge-ok']">
              {{ inSyncNodes }}/{{ totalConfigNodes }}
            </span>
          </div>
          <div v-if="cluster.published_epoch !== undefined" class="c-stat">
            <span class="label">Epoch</span>
            <span class="value mono">{{ cluster.published_epoch }}</span>
          </div>
        </template>
        <template v-else>
          <div class="c-stat">
            <span class="label">Mode</span>
            <span class="badge badge-ok">single-node</span>
          </div>
          <span class="single-note">This node is its own permanent leader.</span>
        </template>
        <span class="c-link" aria-hidden="true">View details →</span>
      </router-link>
    </template>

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
.worker-warning {
  margin: 0 0 1rem;
  padding: 0.75rem 1rem;
  border-radius: 0.5rem;
  background: rgba(255, 159, 67, 0.16);
  color: var(--color-warn);
}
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
  /* Millions still fit beside the icon. */
  font-size: 1.5rem;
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
.tone-success {
  background: rgba(40, 199, 111, 0.16);
  color: var(--color-success);
}
.sub {
  color: var(--color-ink-faint);
  font-size: 0.75rem;
}
.queue-tile {
  text-decoration: none;
  transition: border-color 0.12s ease;
}
.queue-tile:hover {
  border-color: var(--color-brand-400);
}
.loading {
  color: var(--color-ink-faint);
  font-size: 0.875rem;
}

.section-title {
  margin: 2.1rem 0 0.9rem;
}

/* Compact cluster panel — a single card linking to full Cluster Health. */
.cluster {
  display: flex;
  align-items: center;
  gap: 2rem;
  flex-wrap: wrap;
  padding: 1.1rem 1.4rem;
  text-decoration: none;
  color: inherit;
  transition: background 0.12s ease;
}
.cluster:hover {
  background: rgba(225, 222, 245, 0.05);
  text-decoration: none;
}
.c-stat {
  display: grid;
  gap: 0.3rem;
}
.c-stat .label {
  color: var(--color-ink-soft);
  font-size: 0.75rem;
  font-weight: 500;
}
.c-stat .value {
  font-size: 1.1rem;
  font-weight: 700;
  color: var(--color-ink);
}
.single-note {
  color: var(--color-ink-soft);
  font-size: 0.875rem;
}
.c-link {
  margin-left: auto;
  color: var(--color-brand-300);
  font-size: 0.8125rem;
  font-weight: 600;
  white-space: nowrap;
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
