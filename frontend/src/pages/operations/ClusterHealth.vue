<script setup lang="ts">
import { useViewQuery } from '../../composables/useViewQuery'
import { ask } from '../../services/feedback'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import DatabaseServers from '../../components/DatabaseServers.vue'
import DeploymentPanel from '../../components/DeploymentPanel.vue'
import ProxyRoutes from '../../components/ProxyRoutes.vue'
import ValkeyCluster from '../../components/ValkeyCluster.vue'
import PageHeader from '../../components/PageHeader.vue'
import { setMaintenance, type Maintenance } from '../../services/cluster'
import { useAuthStore } from '../../stores/auth'

interface ClusterNode {
  node_id: string
  role: string
  membership_status: string
  healthy: boolean
}
interface ConfigNode {
  node_id: string
  status: string
  hostname: string
  proxy_endpoint: string | null
  adopted_epoch: number
  adopted_checksum: string
  policy_format_supported: number
  config_state: string
  maintenance?: Maintenance | null
}
interface Rollout {
  restarting_node: string | null
  halted: boolean
}
interface ClusterStatus {
  enabled: boolean
  leader_id: string | null
  term: number
  has_quorum: boolean
  nodes: ClusterNode[]
  // 003 config propagation (present in cluster mode only).
  config_nodes?: ConfigNode[]
  published_epoch?: number
  policy_format?: number
  rollout?: Rollout
}

// Map a derived per-node config state to a badge style.
function configBadge(state: string): string {
  switch (state) {
    case 'in_sync':
      return 'badge-ok'
    case 'catching_up':
      return 'badge-warn'
    case 'incompatible':
    case 'conflict':
      return 'badge-bad'
    default:
      return 'badge-off'
  }
}
interface BufferBacklog {
  pending_count: number
  oldest_pending_age_seconds: number | null
  draining: boolean
  postgres_reachable: boolean
  backpressure_active: boolean
}

const status = ref<ClusterStatus | null>(null)
const selectedNode = useViewQuery().get('node')
const buffer = ref<BufferBacklog | null>(null)
const error = ref('')
// Of an action. Looking again does not remove it.
const actionError = ref('')
const auth = useAuthStore()

// Inline kumo-proxy endpoint editing (spec 008). The proxy endpoint is the only
// per-node fact edited here; listeners and egress IP ownership live on the
// Listeners and VMTAs pages.
const editingProxy = ref<string | null>(null)
const proxyDraft = ref('')
const proxySaving = ref(false)

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

function startEditProxy(n: ConfigNode): void {
  editingProxy.value = n.node_id
  proxyDraft.value = n.proxy_endpoint ?? ''
}

function cancelEditProxy(): void {
  editingProxy.value = null
  proxyDraft.value = ''
}

async function saveProxy(nodeId: string): Promise<void> {
  proxySaving.value = true
  actionError.value = ''
  try {
    await apiFetch(`/cluster/nodes/${encodeURIComponent(nodeId)}/proxy`, {
      method: 'PUT',
      body: { proxy_endpoint: proxyDraft.value.trim() },
    })
    editingProxy.value = null
    proxyDraft.value = ''
    await load()
  } catch (e: unknown) {
    actionError.value = messageOf(e)
  } finally {
    proxySaving.value = false
  }
}

// Maintenance (spec 017).
const REFRESH_MS = 10_000
const starting = ref<string | null>(null)
const reason = ref('')
const changing = ref(false)
/** The routes are loaded again when one changes. */
const endpoints = computed(() => JSON.stringify(status.value?.config_nodes?.map((n) => n.proxy_endpoint)))
const hasOthers = computed(() => (status.value?.config_nodes?.length ?? 0) > 1)

function serviceState(n: ConfigNode): [string, string] {
  const m = n.maintenance
  if (!m) return ['In service', 'badge-ok']
  if (m.state === 'empty') return ['Empty, can be switched off', 'badge-ok']
  if (m.state === 'unknown') return ['Maintenance, does not report', 'badge-off']
  const count = m.messages ?? 0
  if (m.state === 'accepting') return ['Still accepts mail', 'badge-warn']
  if (count === 0) return ['Maintenance begins', 'badge-warn']
  return [`${count.toLocaleString()} ${count === 1 ? 'message' : 'messages'} left`, 'badge-warn']
}

async function changeMaintenance(nodeId: string, enabled: boolean, last = false): Promise<void> {
  changing.value = true
  actionError.value = ''
  try {
    const why = enabled ? { reason: reason.value.trim(), confirm_last: last } : {}
    await setMaintenance(nodeId, { enabled, ...why })
    starting.value = null
    reason.value = ''
    await load()
  } catch (e: unknown) {
    const isLast = e instanceof ApiError && e.code === 'LAST_NODE'
    if (!isLast) {
      actionError.value = messageOf(e)
    } else if ((await ask(`${nodeId} is the last node that accepts mail. Stop it anyway?`, 'Stop node'))) {
      await changeMaintenance(nodeId, enabled, true)
    }
  } finally {
    changing.value = false
  }
}

/** The database servers and Valkey are loaded again when it changes. */
const version = ref(0)
const timer = setInterval(() => {
  version.value += 1
  if (status.value?.config_nodes?.some((n) => n.maintenance)) void load()
}, REFRESH_MS)
onBeforeUnmount(() => clearInterval(timer))

async function load(): Promise<void> {
  error.value = ''
  try {
    const [s, b] = await Promise.all([
      apiFetch<{ data: ClusterStatus }>('/cluster/status'),
      apiFetch<{ data: BufferBacklog }>('/cluster/buffer'),
    ])
    status.value = s.data
    buffer.value = b.data
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Cluster Health"
      description="Leadership, quorum, the database servers, Valkey and the event-sync backlog across the cluster. In single-node mode this node is its own permanent leader."
    />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="actionError" class="error" role="alert">{{ actionError }}</p>

    <template v-if="status">
      <p v-if="!status.enabled" class="banner banner-ok">
        Single-node mode — clustering is disabled; this node is the permanent leader.
      </p>

      <div class="grid">
        <div class="card stat">
          <span class="label">Leader</span>
          <span class="value mono">{{ status.leader_id ?? '—' }}</span>
        </div>
        <div class="card stat">
          <span class="label">Term</span>
          <span class="value mono">{{ status.term }}</span>
        </div>
        <div class="card stat">
          <span class="label">Quorum</span>
          <span :class="['badge', status.has_quorum ? 'badge-ok' : 'badge-bad']">
            {{ status.has_quorum ? 'present' : 'lost' }}
          </span>
        </div>
      </div>

      <h3 class="section">Nodes</h3>
      <p v-if="selectedNode" role="status">
        {{ status.nodes.some(n => n.node_id === selectedNode) ? 'Selected node' : 'Node unavailable' }} · {{ selectedNode }}
        <RouterLink to="/operations/cluster">Clear selection</RouterLink>
      </p>
      <div class="card table-card">
        <table>
          <thead>
            <tr>
              <th>Node</th>
              <th>Role</th>
              <th>Membership</th>
              <th>Health</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="n in status.nodes" :key="n.node_id" :class="{ 'selected-node': selectedNode === n.node_id }">
              <td class="mono">{{ n.node_id }}</td>
              <td>
                <span :class="['badge', n.role === 'leader' ? 'badge-ok' : 'badge-off']">{{ n.role }}</span>
              </td>
              <td>{{ n.membership_status }}</td>
              <td>
                <span :class="['badge', n.healthy ? 'badge-ok' : 'badge-bad']">{{ n.healthy ? 'healthy' : 'down' }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <template v-if="status.config_nodes && status.config_nodes.length">
        <h3 id="services" class="section">Service</h3>
        <div class="card table-card">
          <table>
            <thead>
              <tr>
                <th>Node</th>
                <th>State</th>
                <th>Reason</th>
                <th><span class="sr-only">Actions</span></th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="n in status.config_nodes" :key="n.node_id">
                <td class="mono">{{ n.node_id }}</td>
                <td><span :class="['badge', serviceState(n)[1]]">{{ serviceState(n)[0] }}</span></td>
                <td>
                  <input
                    v-if="starting === n.node_id"
                    v-model="reason"
                    type="text"
                    maxlength="200"
                    placeholder="Reason (optional)"
                    aria-label="Reason"
                    @keyup.enter="changeMaintenance(n.node_id, true)"
                    @keyup.esc="starting = null"
                  />
                  <template v-else-if="n.maintenance">
                    {{ n.maintenance.reason || '—' }} ({{ n.maintenance.by }},
                    {{ new Date(n.maintenance.since).toLocaleString() }})
                  </template>
                  <template v-else>—</template>
                </td>
                <td>
                  <template v-if="auth.can('cluster:write')">
                    <button
                      v-if="n.maintenance"
                      type="button"
                      class="link"
                      :disabled="changing"
                      @click="changeMaintenance(n.node_id, false)"
                    >
                      End maintenance
                    </button>
                    <template v-else-if="starting === n.node_id">
                      <button
                        type="button"
                        class="link"
                        :disabled="changing"
                        @click="changeMaintenance(n.node_id, true)"
                      >
                        Stop accepting mail
                      </button>
                      <button type="button" class="link" @click="starting = null">Cancel</button>
                    </template>
                    <button v-else-if="hasOthers" type="button" class="link" @click="starting = n.node_id">
                      Start maintenance
                    </button>
                  </template>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
        <p class="published">
          A node in maintenance refuses new mail with a temporary error and sends what it has.
        </p>

        <DeploymentPanel v-if="hasOthers" />

        <h3 class="section">Configuration propagation</h3>
        <p
          v-if="status.rollout && status.rollout.halted"
          class="banner banner-bad"
          role="alert"
        >
          Rolling restart halted — a node failed health. Reconcile the affected node before re-applying.
        </p>
        <p
          v-else-if="status.rollout && status.rollout.restarting_node"
          class="banner banner-warn"
        >
          Rolling restart in progress: <span class="mono">{{ status.rollout.restarting_node }}</span> is restarting.
        </p>
        <p class="published">
          Published epoch <span class="mono">{{ status.published_epoch ?? '—' }}</span>
          · policy format <span class="mono">{{ status.policy_format ?? '—' }}</span>
        </p>
        <div class="card table-card">
          <table>
            <thead>
              <tr>
                <th>Node</th>
                <th>Hostname</th>
                <th>Proxy endpoint</th>
                <th>Config state</th>
                <th>Adopted epoch</th>
                <th>Checksum</th>
                <th>Format</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="n in status.config_nodes" :key="n.node_id">
                <td class="mono">{{ n.node_id }}</td>
                <td class="mono">{{ n.hostname || '—' }}</td>
                <td class="proxy-cell">
                  <template v-if="editingProxy === n.node_id">
                    <input
                      v-model="proxyDraft"
                      class="proxy-input mono"
                      type="text"
                      placeholder="host:port"
                      aria-label="Proxy endpoint"
                      @keyup.enter="saveProxy(n.node_id)"
                      @keyup.esc="cancelEditProxy"
                    />
                    <button class="link" :disabled="proxySaving" @click="saveProxy(n.node_id)">Save</button>
                    <button class="link" :disabled="proxySaving" @click="cancelEditProxy">Cancel</button>
                  </template>
                  <template v-else>
                    <span class="mono">{{ n.proxy_endpoint || '—' }}</span>
                    <button
                      v-if="auth.can('cluster:write')"
                      class="link"
                      @click="startEditProxy(n)"
                    >
                      Edit
                    </button>
                  </template>
                </td>
                <td><span :class="['badge', configBadge(n.config_state)]">{{ n.config_state }}</span></td>
                <td class="mono">{{ n.adopted_epoch }}</td>
                <td class="mono">{{ n.adopted_checksum ? n.adopted_checksum.slice(0, 12) : '—' }}</td>
                <td class="mono">{{ n.policy_format_supported }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <ProxyRoutes id="proxy-routes" v-if="hasOthers" :endpoints="endpoints" />
      </template>

      <DatabaseServers id="database" :version="version" />
      <ValkeyCluster id="valkey" :version="version" />

      <h3 id="event-buffer" class="section">Event buffer</h3>
      <div v-if="buffer" class="grid">
        <div class="card stat">
          <span class="label">Pending events</span>
          <span class="value mono">{{ buffer.pending_count.toLocaleString() }}</span>
        </div>
        <div class="card stat">
          <span class="label">Database</span>
          <span :class="['badge', buffer.postgres_reachable ? 'badge-ok' : 'badge-bad']">
            {{ buffer.postgres_reachable ? 'reachable' : 'unreachable' }}
          </span>
        </div>
        <div class="card stat">
          <span class="label">State</span>
          <span
            :class="['badge', buffer.backpressure_active ? 'badge-warn' : buffer.draining ? 'badge-ok' : 'badge-off']"
          >
            {{ buffer.backpressure_active ? 'backpressure' : buffer.draining ? 'draining' : 'idle' }}
          </span>
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.selected-node { outline: 1px solid var(--color-brand-300); outline-offset: -1px; }
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
  gap: 1rem;
}
.stat {
  display: grid;
  gap: 0.4rem;
}
.label {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
  font-weight: 500;
}
.value {
  font-size: 1.5rem;
  font-weight: 700;
  color: var(--color-ink);
}
.section {
  margin: 1.75rem 0 0.9rem;
}
.table-card {
  padding: 0;
  overflow: hidden;
}
.table-card :deep(th),
.table-card :deep(td) {
  padding-left: 1.25rem;
}
.published {
  color: var(--color-ink-soft);
  font-size: 0.875rem;
  margin: 0.25rem 0 0.9rem;
}
.proxy-cell {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}
.proxy-input {
  min-width: 10rem;
  padding: 0.25rem 0.4rem;
  border: 1px solid var(--color-border);
  border-radius: 0.3rem;
  background: var(--color-surface);
  color: var(--color-ink);
}
.link {
  background: none;
  border: none;
  color: var(--color-accent);
  cursor: pointer;
  font-size: 0.8125rem;
  padding: 0;
}
.link + .link {
  margin-left: 0.75rem;
}
.link:disabled {
  color: var(--color-ink-soft);
  cursor: default;
}
</style>
