<script setup lang="ts">
import SavedFilters from '../../components/SavedFilters.vue'
import DataTable from '../../components/DataTable.vue'
import Pager from '../../components/Pager.vue'
import { usePagedList } from '../../composables/usePagedList'
import { onMounted, onUnmounted, ref } from 'vue'
import {
  getProcessing,
  listWorkerErrors,
  type Processing,
  type WorkerStatus,
} from '../../services/observe'
import { ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

const REFRESH_MS = 10_000

const processing = ref<Processing | null>(null)
const {rows:errors, query, page, pageSize, total, loading, error, refresh:loadErrors} = usePagedList(listWorkerErrors)
const problem = ref('')
let timer: ReturnType<typeof setInterval> | undefined

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function refresh(): Promise<void> {
  try {
    if (!loading.value) void loadErrors()
    const status = await getProcessing()
    processing.value = status.data
    problem.value = ''
  } catch (e: unknown) {
    problem.value = messageOf(e)
  }
}

const stateOf = (w: WorkerStatus): string => (w.stalled ? 'stalled' : w.state)

const BADGES: Record<string, string> = {
  running: 'badge-ok',
  starting: 'badge-off',
  stopped: 'badge-off',
  waiting: 'badge-warn',
  stalled: 'badge-bad',
}

function ago(time: string | null): string {
  if (!time) return 'never'
  return `${duration(Math.max(0, Math.round((Date.now() - Date.parse(time)) / 1000)))} ago`
}

function duration(secs: number | null): string {
  if (secs === null) return '—'
  if (secs < 120) return `${secs} s`
  if (secs < 7200) return `${Math.floor(secs / 60)} min`
  return `${Math.floor(secs / 3600)} h`
}

onMounted(() => {
  void refresh()
  timer = setInterval(() => void refresh(), REFRESH_MS)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <section>
    <PageHeader
      title="Workers"
      description="Background processing on every node: delivery logs, bounce messages and the suppression list. Refreshes every 10 seconds."
    />
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>

    <template v-if="processing">
      <p class="summary" role="status">
        <span :class="['badge', processing.healthy ? 'badge-ok' : 'badge-bad']">
          {{ processing.healthy ? 'Processing is healthy' : 'Processing needs attention' }}
        </span>
      </p>

      <div class="card table-card" data-table="workers">
        <table class="mobile-records">
          <thead>
            <tr>
              <th>Node</th>
              <th>Worker</th>
              <th>State</th>
              <th>Heartbeat</th>
              <th>Last success</th>
              <th>Restarts</th>
              <th>Last error</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="w in processing.workers" :key="`${w.node_id}/${w.worker}`">
              <td data-label="Node" class="mono">{{ w.node_id }}</td>
              <td data-label="Worker">{{ w.worker }}</td>
              <td data-label="State">
                <span :class="['badge', BADGES[stateOf(w)] ?? 'badge-off']">{{ stateOf(w) }}</span>
              </td>
              <td data-label="Heartbeat" :title="w.heartbeat_at">{{ ago(w.heartbeat_at) }}</td>
              <td data-label="Last success" :title="w.last_success_at ?? ''">{{ ago(w.last_success_at) }}</td>
              <td data-label="Restarts">{{ w.restarts }}</td>
              <td data-label="Last error">
                <template v-if="!w.last_error">—</template>
                <span v-else-if="stateOf(w) === 'running'" class="recovered">
                  Recovered from: {{ w.last_error }}
                </span>
                <template v-else>{{ w.last_error }}</template>
              </td>
            </tr>
            <tr v-if="processing.workers.length === 0">
              <td colspan="7" class="empty">No worker has reported yet.</td>
            </tr>
          </tbody>
        </table>
      </div>

      <h3>Event streams</h3>
      <p v-if="processing.streams_error" class="error" role="alert">
        The event store cannot be read: {{ processing.streams_error }}
      </p>
      <div v-else class="card table-card" data-table="streams">
        <table class="mobile-records">
          <thead>
            <tr>
              <th>Stream</th>
              <th>Waiting</th>
              <th>Unacknowledged</th>
              <th>Oldest</th>
              <th>Set aside</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="s in processing.streams" :key="s.stream">
              <td data-label="Stream" class="mono">{{ s.stream }}</td>
              <td data-label="Waiting">{{ s.waiting ?? 'unknown' }}</td>
              <td data-label="Unacknowledged">{{ s.unacknowledged }}</td>
              <td data-label="Oldest">{{ duration(s.oldest_age_secs) }}</td>
              <td data-label="Set aside" title="Events that can never be stored, kept in the .deadletter stream">
                {{ s.dead_lettered }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <h3>Errors</h3>
    <p v-if="error" role="alert" class="error">{{ error }}</p>
    <input v-model="query" type="search" placeholder="Search worker errors…" />
    <SavedFilters scope="operations/Workers" :filters="{q:query}" @apply="query=$event.q" />
    <Pager v-model:page="page" v-model:page-size="pageSize" :total="total" />

    <DataTable name="Worker errors" data-table="errors" :rows="errors" :columns="['occurred_at','worker','error']"
      paged :loading="loading" :error="error" :empty="query ? 'No matching errors.' : 'No errors recorded.'" />
  </section>
</template>

<style scoped>
.summary {
  margin: 0 0 1rem;
}
h3 {
  margin: 1.75rem 0 0.75rem;
}
.table-card {
  padding: 0;
  overflow-x: auto;
}
.table-card :deep(th),
.table-card :deep(td) {
  padding-left: 1.25rem;
}
.mono {
  font-family: var(--font-mono);
  font-size: 0.75rem;
  color: var(--color-ink-soft);
  white-space: nowrap;
}
.recovered {
  color: var(--color-ink-soft);
}
.empty {
  color: var(--color-ink-soft);
  text-align: center;
}
</style>
