<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, ref } from 'vue'
import CrudList from '../outbound/CrudList.vue'
import { apiFetch } from '../../services/http'
import { useAuthStore } from '../../stores/auth'

interface TableResult {
  table: string
  dropped: number
  compressed: number
  freed_bytes: number
  error: string | null
}
interface State {
  confirmed_at: string | null
  last_run_at: string | null
  last_result: TableResult[] | null
}

const MIB = 1024 * 1024

const canWrite = computed(() => useAuthStore().can('settings:write'))
const state = ref<State | null>(null)
const busy = ref(false)
const problem = ref('')

async function load(): Promise<void> {
  state.value = (await apiFetch<{ data: State }>('/retention/state')).data
}

async function attempt(action: () => Promise<void>): Promise<void> {
  problem.value = ''
  busy.value = true
  try {
    await action()
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  } finally {
    busy.value = false
  }
}

const post = (action: 'confirm' | 'run'): Promise<void> =>
  attempt(async () => {
    const question =
      action === 'run'
        ? 'Delete and compress old data now? Deleted data cannot be restored.'
        : 'Allow deleting old data as set below, now and every day? Deleted data cannot be restored.'
    if (!(await ask(question, 'Run retention'))) return
    await apiFetch(`/retention/${action}`, { method: 'POST' })
    await load()
  })

function describe(r: TableResult): string {
  const done = `${r.dropped} chunks deleted, ${r.compressed} compressed`
  return `${done}, ${(r.freed_bytes / MIB).toFixed(1)} MiB freed`
}

onMounted(() => attempt(load))
</script>

<template>
  <div>
    <CrudList />
    <section v-if="state || problem" class="card run" aria-label="Retention runs">
      <template v-if="state && !state.confirmed_at">
        <p class="error">
          Nothing is deleted yet. Earlier versions saved these policies without using them, so check
          them first.
        </p>
        <button v-if="canWrite" type="button" :disabled="busy" @click="post('confirm')">
          Allow deleting
        </button>
      </template>
      <template v-else-if="state">
        <p>
          Runs every day. Data is stored in chunks of 7 days, and a chunk is deleted when all of it
          is too old, so data can stay up to 7 days longer.
        </p>
        <p v-if="state.last_run_at">Last run: {{ new Date(state.last_run_at).toLocaleString() }}</p>
        <ul v-if="state.last_result?.length">
          <li v-for="r in state.last_result" :key="r.table">
            <code>{{ r.table }}</code> {{ describe(r) }}
            <span v-if="r.error" class="error">Stopped: {{ r.error }}</span>
          </li>
        </ul>
        <button v-if="canWrite" type="button" :disabled="busy" @click="post('run')">
          {{ busy ? 'Running…' : 'Run now' }}
        </button>
      </template>
      <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    </section>
  </div>
</template>

<style scoped>
.run {
  display: grid;
  gap: 0.75rem;
  justify-items: start;
  margin-top: 1.25rem;
  font-size: 0.875rem;
}
.run p,
.run ul {
  margin: 0;
}
.run ul {
  padding-left: 1.1rem;
}
</style>
