<script setup lang="ts">
import { ask } from '../services/feedback'
// The configuration that goes through the cluster node by node right now, or the last one.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import {
  listDeployments,
  resolveDeployment,
  type Deployment,
  type Resolution,
  type Turn,
} from '../services/cluster'
import { useAuthStore } from '../stores/auth'

const REFRESH_MS = 3000

/** `onlyCurrent`: nothing about one that had ended when the page was opened. */
const props = defineProps<{ onlyCurrent?: boolean }>()
const emit = defineEmits<{ active: [boolean] }>()
const auth = useAuthStore()
const router = useRouter()
const latest = ref<Deployment | null>(null)
const problem = ref('')
const busy = ref(false)
let timer: ReturnType<typeof setTimeout> | undefined
let gone = false

const unfinished = computed(() => ['running', 'stopped'].includes(latest.value?.state ?? ''))
const wasActive = ref(false)
const shown = computed(() =>
  !props.onlyCurrent || wasActive.value ? latest.value : null,
)
const failed = computed(() => latest.value?.nodes.find((n) => n.state === 'failed'))

const STATES: Record<Turn['state'], [string, string]> = {
  waiting: ['Waiting', 'badge-off'],
  installing: ['Installing', 'badge-warn'],
  checking: ['Checking', 'badge-warn'],
  done: ['Done', 'badge-ok'],
  failed: ['Failed', 'badge-bad'],
  skipped: ['Skipped', 'badge-off'],
  excluded: ['Left out', 'badge-bad'],
}

const HEADLINES: Record<Deployment['state'], string> = {
  running: 'is being installed node by node',
  stopped: 'stopped',
  done: 'was installed node by node',
  cancelled: 'was cancelled. Nodes that did not have it keep the earlier configuration',
}

async function load(): Promise<void> {
  clearTimeout(timer)
  try {
    latest.value = (await listDeployments())[0] ?? null
    problem.value = ''
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
  if (gone) return
  if (unfinished.value) wasActive.value = true
  emit('active', unfinished.value)
  if (latest.value?.state === 'running') timer = setTimeout(load, REFRESH_MS)
}

async function resolve(action: Resolution, then?: string): Promise<void> {
  if (!latest.value) return
  busy.value = true
  try {
    await resolveDeployment(latest.value.id, action)
    await load()
    if (then) await router.push(then)
  } catch (e: unknown) {
    const message = e instanceof Error ? e.message : 'Unexpected error'
    await load()
    problem.value = message
  } finally {
    busy.value = false
  }
}

async function cancel(): Promise<void> {
  const question = 'Cancel? Nodes that do not have the configuration yet keep the earlier one.'
  if ((await ask(question, 'Cancel deployment'))) void resolve('cancel')
}

onMounted(load)
onBeforeUnmount(() => {
  gone = true
  clearTimeout(timer)
})
defineExpose({ load })
</script>

<template>
  <div v-if="shown || problem" class="card deployment">
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <template v-if="shown">
      <h3 aria-live="polite">v{{ shown.version }} {{ HEADLINES[shown.state] }}</h3>
      <p v-if="shown.finished_at" class="soft">{{ new Date(shown.finished_at).toLocaleString() }}</p>
      <p v-if="shown.state === 'stopped'" class="error" role="alert">
        {{ shown.reason }}. The nodes after it keep the earlier configuration.
      </p>
      <ol class="turns">
        <li v-for="n in shown.nodes" :key="n.node_id">
          <span class="mono">{{ n.node_id }}</span>
          <span :class="['badge', STATES[n.state][1]]">{{ STATES[n.state][0] }}</span>
          <span v-if="n.error && ['skipped', 'excluded'].includes(n.state)" class="soft">{{ n.error }}</span>
        </li>
      </ol>
      <div v-if="unfinished && auth.can('cluster:write')" class="actions">
        <template v-if="shown.state === 'stopped'">
          <button type="button" :disabled="busy" @click="resolve('retry')">
            Try {{ failed?.node_id }} again
          </button>
          <button type="button" :disabled="busy" @click="resolve('skip')">Continue without it</button>
          <button
            v-if="shown.previous_version !== null && shown.previous_version !== shown.version"
            type="button"
            :disabled="busy"
            @click="resolve('cancel', '/operations/config-history')"
          >
            Cancel and restore v{{ shown.previous_version }}…
          </button>
        </template>
        <button type="button" :disabled="busy" @click="cancel">Cancel</button>
      </div>
    </template>
  </div>
</template>

<style scoped>
.deployment {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 0.75rem;
}
.deployment h3,
.deployment p {
  margin: 0;
}
.turns {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem 1.5rem;
  margin: 0;
  padding-left: 1.2rem;
  font-size: 0.875rem;
}
.turns li {
  margin-right: 1rem;
}
.turns .badge {
  margin: 0 0.5rem;
}
.soft {
  color: var(--color-ink-soft);
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem;
}
</style>
