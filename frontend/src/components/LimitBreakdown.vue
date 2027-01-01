<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { allocationLabel, fetchEffectiveLimits, formatLimit, type EffectiveLimits } from '../services/effectiveLimits'
import { useAuthStore } from '../stores/auth'

const props = defineProps<{ vmtaId: string }>()
const auth = useAuthStore()
const nodeId = ref('')
const reading = ref<EffectiveLimits | null>(null)
const nodes = ref<NonNullable<EffectiveLimits['allocation']['nodes']>>([])
const loading = ref(false)
const failed = ref(false)
let request = 0

const limitNames: Record<string, string> = {
  daily_allowance: 'Daily allowance',
  warmup_rate: 'Refill rate',
  warmup_burst: 'Burst',
  connections: 'Concurrent connections',
}
const adoptionNames = { current: 'Current snapshot', different: 'Different snapshot', missing: 'Snapshot unavailable' }
const scheduleNames = { draft: 'Draft warm-up', active: 'Active warm-up', paused: 'Paused warm-up', completed: 'Completed warm-up' }

async function load(): Promise<void> {
  const turn = ++request
  const node = auth.can('cluster:read') ? nodeId.value : ''
  loading.value = true
  reading.value = null
  failed.value = false
  try {
    const data = await fetchEffectiveLimits(props.vmtaId, node)
    if (turn !== request) return
    reading.value = data
    nodes.value = data.allocation.nodes ?? []
  } catch {
    if (turn === request) failed.value = true
  } finally {
    if (turn === request) loading.value = false
  }
}
watch([() => props.vmtaId, () => auth.can('cluster:read')], () => {
  nodes.value = []
  nodeId.value = ''
  void load()
})
onMounted(load)
onUnmounted(() => { request++ })
</script>

<template>
  <section class="card limits" aria-labelledby="sending-limits-title">
    <div class="heading">
      <h3 id="sending-limits-title">Effective sending limits</h3>
      <button type="button" class="btn-ghost" :disabled="loading" @click="load">Refresh limits</button>
    </div>
    <div v-if="auth.can('cluster:read') && nodes.length" class="node-controls">
      <label>Policy on node
        <select v-model="nodeId" @change="load">
          <option value="">All nodes</option>
          <option v-for="node in nodes" :key="node.id" :value="node.id">{{ node.id }}</option>
        </select>
      </label>
      <RouterLink :to="{ path: '/operations/kumo-config', query: { view: 'deployments' } }">Deployment status</RouterLink>
    </div>
    <p v-if="loading" role="status">Reading limit evidence…</p>
    <p v-else-if="failed" role="status">Limit evidence is unavailable. Refresh to try again.</p>
    <template v-else-if="reading">
      <p class="summary">
        <time :datetime="reading.observed_at">Observed {{ new Date(reading.observed_at).toLocaleString() }}</time>
        <span>{{ reading.enabled ? 'Enabled VMTA' : 'Disabled VMTA' }}</span>
        <span>{{ reading.schedule ? scheduleNames[reading.schedule] : 'No warm-up schedule' }}</span>
      </p>
      <p>
        <strong>{{ allocationLabel(reading.allocation.mode, reading.allocation.parts) }}</strong>
        <template v-if="reading.allocation.mode !== 'single'">
          · {{ reading.allocation.adopted }} of {{ reading.allocation.participants }} nodes on the published snapshot
        </template>
      </p>
      <p v-if="reading.allocation.saved_shared && reading.allocation.mode !== 'shared'" class="soft">
        Shared limits are configured and awaiting adoption.
      </p>
      <ul v-if="auth.can('cluster:read') && nodes.length" class="node-list">
        <li v-for="node in nodes" :key="node.id">
          {{ node.id }} · {{ adoptionNames[node.adoption] }}<template v-if="node.maintenance"> · Maintenance</template>
        </li>
      </ul>
      <p v-for="warning in reading.warnings" :key="warning" role="status">{{ warning }}</p>
      <div class="scroll">
        <table>
          <thead><tr><th scope="col">Limit</th><th scope="col">Configured or calculated</th><th scope="col">Recorded policy</th></tr></thead>
          <tbody>
            <tr v-for="limit in reading.limits" :key="limit.key">
              <th scope="row">
                {{ limitNames[limit.key] ?? limit.key }}
                <span class="soft">{{ limit.origin }}</span>
                <span v-if="limit.scope" class="soft">{{ limit.scope }}</span>
              </th>
              <td>{{ formatLimit(limit.configured, limit.unit) }}</td>
              <td>
                {{ formatLimit(limit.applied, limit.unit) }}
                <span class="soft">{{ limit.reason }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <p v-if="reading.usage">
        {{ formatLimit(reading.usage.used, 'messages') }} used · {{ formatLimit(reading.usage.remaining, 'messages') }} remaining
      </p>
      <p v-else class="soft">Remaining allowance is unknown. No live counter for the allowance window is available.</p>
    </template>
  </section>
</template>

<style scoped>
.limits { margin-bottom: 1rem; }
.heading, .node-controls, .summary { display: flex; flex-wrap: wrap; align-items: baseline; gap: .5rem 1rem; }
.heading { justify-content: space-between; }
.heading h3 { margin-top: 0; }
.node-controls { margin-bottom: .75rem; }
.node-controls select { margin-left: .4rem; }
.node-list { margin: .25rem 0 .75rem 1rem; list-style: disc; }
.summary, .soft { color: var(--color-ink-soft); font-size: .85rem; }
.scroll { overflow-x: auto; margin: .5rem 0; }
table { width: 100%; }
td .soft, th .soft { display: block; font-weight: normal; }
</style>
