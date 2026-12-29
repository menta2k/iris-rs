<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { apiFetch, ApiError } from '../services/http'
import { useAuthStore } from '../stores/auth'
import { fetchQueues } from '../services/queues'
import PageHeader from '../components/PageHeader.vue'
import DashboardStats from '../components/DashboardStats.vue'
import ActivityPanel from '../components/ActivityPanel.vue'
import { fetchAlertSummary, type AlertSummary } from '../services/alerts'
import DatabaseServers from '../components/DatabaseServers.vue'
import NodeServices from '../components/NodeServices.vue'
import TopProviders from '../components/TopProviders.vue'
import RoutingRuleStats from '../components/RoutingRuleStats.vue'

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

const auth = useAuthStore()
const summary = ref<Summary | null>(null)
const cluster = ref<ClusterStatus | null>(null)
/** Total messages across all MTA queues; null while unknown/unavailable. */
const queued = ref<number | null>(null)
const queueCount = ref(0)
const error = ref('')

const hours = ref(24)
const updated = ref('')
const refreshing = ref(false)
const version = ref(0)
const alerts = ref<AlertSummary>()
const stale = ref(false)
const range = [[1,'This hour'],[6,'6 hours'],[24,'24 hours'],[168,'7 days'],[720,'30 days']]
async function refresh() {
  if (refreshing.value) return
  refreshing.value=true
  error.value=''
  version.value++
  const tasks:Promise<void>[] = [
    apiFetch<{data:Summary}>('/dashboard/summary').then(reply=>{
      summary.value=reply.data
      updated.value=new Date().toLocaleTimeString()
    }).catch((e:unknown)=>{ error.value=e instanceof ApiError ? e.message : 'Failed to load dashboard' }),
  ]
  if (auth.can('queue:read')) tasks.push(fetchQueues({page:1,pageSize:1}).then(({meta})=>{
    queued.value=meta.nodes.length ? meta.messages:null
    queueCount.value=meta.total
    stale.value=meta.nodes.some(node=>node.stale || !!node.error)
  }).catch(()=>{ queued.value=null }))
  if (auth.can('cluster:read')) tasks.push(apiFetch<{data:ClusterStatus}>('/cluster/status')
    .then(reply=>{cluster.value=reply.data}).catch(()=>{cluster.value=null}))
  if (auth.can('alerts:read')) tasks.push(fetchAlertSummary().then(value=>{alerts.value=value}).catch(()=>{alerts.value=undefined}))
  await Promise.all(tasks)
  refreshing.value=false
}
onMounted(refresh)

const healthyNodes = computed(() => cluster.value?.nodes.filter((n) => n.healthy).length ?? 0)
const totalNodes = computed(() => cluster.value?.nodes.length ?? 0)
const inSyncNodes = computed(
  () => cluster.value?.config_nodes?.filter((n) => n.config_state === 'in_sync').length ?? 0,
)
const totalConfigNodes = computed(() => cluster.value?.config_nodes?.length ?? 0)
const configDrift = computed(
  () => totalConfigNodes.value > 0 && inSyncNodes.value < totalConfigNodes.value,
)

</script>

<template>
  <section>
    <PageHeader title="Dashboard" :description="updated ? 'Summary updated at '+updated : 'Mail delivery and system health'">
      <template #actions>
        <select v-model="hours" aria-label="Activity range">
          <option v-for="[value,label] in range" :key="value" :value="value">{{label}}</option>
        </select>
        <button class="btn-ghost" :disabled="refreshing" @click="refresh">{{refreshing?'Refreshing…':'Refresh'}}</button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <p v-if="summary && !summary.workers_healthy" class="worker-warning" role="alert">
      Background processing has a problem. New deliveries, bounces and suppressions may be missing.
      <router-link v-if="auth.can('worker-logs:read')" to="/operations/workers">Open Workers</router-link>
    </p>

    <div class="health card">
      <span v-if="summary" class="badge" :class="summary.workers_healthy ? 'badge-ok':'badge-bad'">
        {{summary.workers_healthy?'Workers healthy':'Processing interrupted'}}
      </span>
      <router-link v-if="auth.can('alerts:read')" to="/operations/alerts"
        :class="{bad:alerts?.critical}">
        {{alerts ? (alerts.critical+alerts.warning+alerts.info)+' open alerts' : 'View alerts'}}
      </router-link>
      <router-link v-if="auth.can('queue:read')" to="/operations/queues">
        {{queued===null?'Queue depth unavailable':queued.toLocaleString()+' queued in '+queueCount+' queues'}}{{stale && queued!==null?' · partial data':''}}
      </router-link>
      <router-link v-if="cluster" to="/operations/cluster"
        :class="{bad:cluster.enabled && (!cluster.has_quorum || healthyNodes!==totalNodes || configDrift)}">
        {{cluster.enabled ? healthyNodes+'/'+totalNodes+' nodes healthy' : 'Single node'}}
        {{cluster.enabled && !cluster.has_quorum ? ' · quorum lost':''}}{{configDrift?' · drift':''}}
      </router-link>
    </div>
    <NodeServices v-if="auth.can('cluster:read')" :version="version" />
    <DatabaseServers v-if="auth.can('cluster:read')" :version="version" />
    <p v-if="summary?.counted_from" class="loading" role="status">
      Older mail is still being counted. The numbers are complete since
      {{ new Date(summary.counted_from).toLocaleString() }}.
    </p>

    <ActivityPanel :key="version" :hours="hours" :partial="!!summary?.counted_from" />
    <RoutingRuleStats :key="'rules'+version" :hours="hours" />
    <TopProviders :key="'providers'+version" />
    <details class="history">
      <summary>Historical statistics and message sizes</summary>
      <p v-if="summary">All recorded mail · {{summary.total_messages.toLocaleString()}} messages · {{summary.bounces.toLocaleString()}} bounces · {{summary.suppressions.toLocaleString()}} suppressions · {{summary.probes.toLocaleString()}} probes</p>
      <DashboardStats :key="'history'+version" />
    </details>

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
.health {display:flex;flex-wrap:wrap;align-items:center;gap:1rem 2rem;font-size:.875rem;padding:1rem;margin-bottom:1rem}
.health a:not(.bad) {color:var(--color-ink)}
.history {margin-top:1rem}
.history summary {color:var(--color-brand-300);cursor:pointer}
.history p,.loading {font-size:.875rem;color:var(--color-ink-soft);margin:.75rem 0}
select {width:auto}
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
</style>
