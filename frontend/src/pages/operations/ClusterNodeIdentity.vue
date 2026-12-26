<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'
import PageHeader from '../../components/PageHeader.vue'

// Spec 008: operator-managed per-node listeners + egress identity. The cluster
// registry is authoritative; edits apply on the target node's next reconcile
// (no restart). Writes require `cluster:write` and are leader-only server-side.

interface Listener {
  id?: string
  name: string
  kind: string
  bind: string
  port: number
  hostname: string
  relay_allowlist: string[]
  tls_enabled: boolean
  tls_cert_path: string
  tls_key_path: string
  require_auth: boolean
  max_message_size: number
  allowed_from_domains: string[]
  enabled: boolean
}

interface NodeIdentity {
  node_id: string
  status: string
  hostname: string
  listeners: Listener[]
  owned_egress_ips: string[]
  proxy_endpoint: string | null
}

const auth = useAuthStore()
const canWrite = computed((): boolean => auth.can('cluster:write'))

const nodes = ref<NodeIdentity[]>([])
const selectedId = ref<string>('')
const listeners = ref<Listener[]>([])
const ownedEgressText = ref<string>('')
const proxyEndpoint = ref<string>('')

const error = ref<string>('')
const notice = ref<string>('')
const loading = ref<boolean>(false)

const selected = computed((): NodeIdentity | undefined =>
  nodes.value.find((n) => n.node_id === selectedId.value),
)

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

function newListener(): Listener {
  return {
    name: '',
    kind: 'inbound-mx',
    bind: '0.0.0.0',
    port: 25,
    hostname: '',
    relay_allowlist: [],
    tls_enabled: false,
    tls_cert_path: '',
    tls_key_path: '',
    require_auth: false,
    max_message_size: 0,
    allowed_from_domains: [],
    enabled: true,
  }
}

// Copy the selected node's identity into the editable form (deep copy so edits
// are not applied until the operator saves).
function loadForm(node: NodeIdentity): void {
  listeners.value = node.listeners.map((l) => ({
    ...l,
    relay_allowlist: [...l.relay_allowlist],
    allowed_from_domains: [...l.allowed_from_domains],
  }))
  ownedEgressText.value = node.owned_egress_ips.join('\n')
  proxyEndpoint.value = node.proxy_endpoint ?? ''
}

function select(nodeId: string): void {
  selectedId.value = nodeId
  error.value = ''
  notice.value = ''
  const node = nodes.value.find((n) => n.node_id === nodeId)
  if (node) loadForm(node)
}

async function load(): Promise<void> {
  loading.value = true
  error.value = ''
  try {
    const reply = await apiFetch<{ data: NodeIdentity[] }>('/cluster/nodes')
    nodes.value = reply.data
    if (nodes.value.length && !selectedId.value) {
      select(nodes.value[0].node_id)
    } else if (selected.value) {
      loadForm(selected.value)
    }
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    loading.value = false
  }
}

function addListener(): void {
  listeners.value = [...listeners.value, newListener()]
}
function removeListener(index: number): void {
  listeners.value = listeners.value.filter((_, i) => i !== index)
}

// Parse a textarea of IPs (newline/comma separated) into a trimmed, non-empty list.
function parseList(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((s) => s.trim())
    .filter((s) => s.length > 0)
}

async function saveListeners(): Promise<void> {
  if (!selectedId.value) return
  error.value = ''
  notice.value = ''
  try {
    const body = {
      listeners: listeners.value.map((l) => ({
        name: l.name,
        kind: l.kind,
        bind: l.bind,
        port: Number(l.port),
        hostname: l.hostname,
        relay_allowlist: l.relay_allowlist,
        tls_enabled: l.tls_enabled,
        tls_cert_path: l.tls_cert_path,
        tls_key_path: l.tls_key_path,
        require_auth: l.require_auth,
        max_message_size: Number(l.max_message_size),
        allowed_from_domains: l.allowed_from_domains,
        enabled: l.enabled,
      })),
    }
    const reply = await apiFetch<{ data: NodeIdentity }>(
      `/cluster/nodes/${encodeURIComponent(selectedId.value)}/listeners`,
      { method: 'PUT', body },
    )
    applyUpdated(reply.data)
    notice.value = 'Listeners saved — the node applies them on its next reconcile.'
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

async function saveEgress(): Promise<void> {
  if (!selectedId.value) return
  error.value = ''
  notice.value = ''
  try {
    const body = {
      owned_egress_ips: parseList(ownedEgressText.value),
      proxy_endpoint: proxyEndpoint.value.trim(),
    }
    const reply = await apiFetch<{ data: NodeIdentity }>(
      `/cluster/nodes/${encodeURIComponent(selectedId.value)}/egress`,
      { method: 'PUT', body },
    )
    applyUpdated(reply.data)
    notice.value = 'Egress identity saved — the node applies it on its next reconcile.'
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

// Merge a server-returned updated node back into the list + form.
function applyUpdated(updated: NodeIdentity): void {
  nodes.value = nodes.value.map((n) => (n.node_id === updated.node_id ? updated : n))
  loadForm(updated)
}

onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Node Identity"
      description="Per-node listeners and egress identity. The cluster registry is authoritative — edits apply on the target node's next reconcile, without a restart. In single-node mode this manages the local node."
    />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="notice" class="banner banner-ok">{{ notice }}</p>
    <p v-if="!canWrite" class="banner banner-warn">
      You have read-only access (cluster:read). Editing requires the cluster:write permission.
    </p>

    <template v-if="nodes.length">
      <div class="node-tabs">
        <button
          v-for="n in nodes"
          :key="n.node_id"
          :class="['tab', n.node_id === selectedId ? 'tab-active' : '']"
          @click="select(n.node_id)"
        >
          <span class="mono">{{ n.node_id }}</span>
          <span :class="['badge', n.status === 'active' ? 'badge-ok' : 'badge-off']">{{ n.status }}</span>
        </button>
      </div>

      <template v-if="selected">
        <h3 class="section">Listeners</h3>
        <div class="card">
          <table v-if="listeners.length">
            <thead>
              <tr>
                <th>Name</th>
                <th>Kind</th>
                <th>Bind</th>
                <th>Port</th>
                <th>Hostname (EHLO)</th>
                <th>TLS</th>
                <th>Auth</th>
                <th>Enabled</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="(l, i) in listeners" :key="i">
                <td><input v-model="l.name" :disabled="!canWrite" class="in" /></td>
                <td>
                  <select v-model="l.kind" :disabled="!canWrite" class="in">
                    <option value="inbound-mx">inbound-mx</option>
                    <option value="submission">submission</option>
                  </select>
                </td>
                <td><input v-model="l.bind" :disabled="!canWrite" class="in mono" /></td>
                <td><input v-model.number="l.port" type="number" :disabled="!canWrite" class="in in-port" /></td>
                <td><input v-model="l.hostname" :disabled="!canWrite" class="in mono" /></td>
                <td><input v-model="l.tls_enabled" type="checkbox" :disabled="!canWrite" /></td>
                <td><input v-model="l.require_auth" type="checkbox" :disabled="!canWrite" /></td>
                <td><input v-model="l.enabled" type="checkbox" :disabled="!canWrite" /></td>
                <td>
                  <button v-if="canWrite" class="btn-link danger" @click="removeListener(i)">remove</button>
                </td>
              </tr>
            </tbody>
          </table>
          <p v-else class="empty">No listeners configured on this node.</p>
          <div v-if="canWrite" class="actions">
            <button class="btn" @click="addListener">Add listener</button>
            <button class="btn btn-primary" @click="saveListeners">Save listeners</button>
          </div>
        </div>

        <h3 class="section">Egress identity</h3>
        <div class="card egress">
          <label class="field">
            <span class="label">Owned egress IPs (one per line)</span>
            <textarea v-model="ownedEgressText" :disabled="!canWrite" rows="3" class="in mono"></textarea>
          </label>
          <label class="field">
            <span class="label">Proxy endpoint (host:port — how peers reach this node's IPs)</span>
            <input v-model="proxyEndpoint" :disabled="!canWrite" class="in mono" placeholder="10.0.0.2:5000" />
          </label>
          <div v-if="canWrite" class="actions">
            <button class="btn btn-primary" @click="saveEgress">Save egress</button>
          </div>
        </div>
      </template>
    </template>
    <p v-else-if="!loading" class="empty">No cluster nodes are registered yet.</p>
  </section>
</template>

<style scoped>
.node-tabs {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem;
  margin-bottom: 1rem;
}
.tab {
  display: inline-flex;
  align-items: center;
  gap: 0.5rem;
  padding: 0.4rem 0.75rem;
  border: 1px solid var(--color-border);
  border-radius: 0.5rem;
  background: var(--color-surface);
  cursor: pointer;
}
.tab-active {
  border-color: var(--color-accent);
  box-shadow: 0 0 0 1px var(--color-accent);
}
.section {
  margin: 1.5rem 0 0.75rem;
}
.in {
  width: 100%;
  padding: 0.3rem 0.4rem;
  border: 1px solid var(--color-border);
  border-radius: 0.375rem;
  background: var(--color-surface);
  color: var(--color-ink);
}
.in-port {
  width: 6rem;
}
.field {
  display: grid;
  gap: 0.35rem;
  margin-bottom: 0.9rem;
}
.label {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
  font-weight: 500;
}
.actions {
  display: flex;
  gap: 0.5rem;
  margin-top: 0.9rem;
}
.empty {
  color: var(--color-ink-soft);
  padding: 0.5rem 0;
}
.btn-link.danger {
  color: var(--color-danger, #c0392b);
  background: none;
  border: none;
  cursor: pointer;
}
</style>
