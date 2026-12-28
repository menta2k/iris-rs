<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { fetchProxyRoutes, type ProxyRoute } from '../services/cluster'
import { ApiError } from '../services/http'

/** Whether every node can send from every address, directly or through a proxy. */
const props = defineProps<{ endpoints: string }>()

const routes = ref<ProxyRoute[]>([])
const error = ref('')
const loaded = ref(false)

const LABELS: Record<ProxyRoute['level'], [string, string]> = {
  ok: ['works', 'badge-ok'],
  warning: ['check', 'badge-warn'],
  failed: ['fails', 'badge-bad'],
  unknown: ['unknown', 'badge-off'],
}
const SHOWN = 5

interface Group {
  key: string
  route: ProxyRoute
  ips: string[]
}

/** Addresses with the same result are one row; problems come first. */
const groups = computed<Group[]>(() => {
  const found = new Map<string, Group>()
  for (const r of routes.value) {
    const key = JSON.stringify([r.node_id, r.owner_node, r.endpoint, r.state, r.detail])
    const group = found.get(key)
    found.set(key, { key, route: r, ips: [...(group?.ips ?? []), r.ip] })
  }
  const order = ['failed', 'warning', 'unknown', 'ok']
  return [...found.values()].sort((a, b) => order.indexOf(a.route.level) - order.indexOf(b.route.level))
})

function list(ips: string[]): string {
  const more = ips.length - SHOWN
  return ips.slice(0, SHOWN).join(', ') + (more > 0 ? ` and ${more} more` : '')
}

function way(r: ProxyRoute): string {
  if (r.endpoint) return `${r.owner_node ? `proxy of ${r.owner_node}, ` : ''}${r.endpoint}`
  return r.state === 'no_proxy' ? `${r.owner_node} (no proxy)` : 'directly'
}

async function load(): Promise<void> {
  try {
    routes.value = await fetchProxyRoutes()
    error.value = ''
    loaded.value = true
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'The routes could not be loaded'
  }
}
onMounted(load)
watch(() => props.endpoints, load)
</script>

<template>
  <div>
    <h3 class="section">Routes to the sending addresses</h3>
    <p class="note">
      Each node checks every minute whether it can send from each address, through the proxy of the node that has it. This is the applied configuration.
      <button type="button" class="link" @click="load">Refresh</button>
    </p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-else-if="loaded && !groups.length" class="note">No enabled VMTA yet.</p>
    <div v-if="groups.length" class="card table-card">
      <table>
        <thead>
          <tr>
            <th>From node</th>
            <th>Through</th>
            <th>Addresses</th>
            <th>Result</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="g in groups" :key="g.key">
            <td class="mono">{{ g.route.node_id }}</td>
            <td class="mono">{{ way(g.route) }}</td>
            <td class="mono" :title="g.ips.join(', ')">{{ list(g.ips) }}</td>
            <td>
              <span :class="['badge', LABELS[g.route.level][1]]">{{ LABELS[g.route.level][0] }}</span>
              <template v-if="g.route.level !== 'ok'">
                <div>{{ g.route.detail }}</div>
                <div class="note">{{ g.route.advice }}</div>
              </template>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </div>
</template>

<style scoped>
.section { margin: 1.5rem 0 0.5rem; }
.note { color: var(--color-ink-soft); font-size: 0.8125rem; margin: 4px 0; }
td { vertical-align: top; }
td.mono { overflow-wrap: anywhere; }
</style>
