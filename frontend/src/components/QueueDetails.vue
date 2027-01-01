<script setup lang="ts">
import { ask } from '../services/feedback'
import { computed, onMounted, ref } from 'vue'
import { ApiError } from '../services/http'
import {
  fetchQueueErrors,
  parseQueue,
  runQueueAction,
  type NodeResult,
  type QueueActionName,
  type QueueError,
  type QueueNode,
  type QueueRow,
} from '../services/queues'
import { useAuthStore } from '../stores/auth'
import QueueMove from './QueueMove.vue'

const props = defineProps<{
  queue: QueueRow
  nodes: QueueNode[]
  /** The node that the page shows. */
  filter: string
  /** Whether the numbers are still being updated. */
  current: boolean
}>()
const emit = defineEmits<{ close: []; changed: [] }>()

const DURATIONS = [
  { label: 'Until resumed', secs: 0 },
  { label: '15 minutes', secs: 900 },
  { label: '1 hour', secs: 3600 },
  { label: '6 hours', secs: 21_600 },
  { label: '1 day', secs: 86_400 },
  { label: '7 days', secs: 604_800 },
]
const STATES: Record<NodeResult['state'], string> = {
  done: 'Done',
  failed: 'Failed',
  expired: 'No answer',
  running: 'Running',
  pending: 'Waiting',
}

const auth = useAuthStore()
const parts = computed(() => parseQueue(props.queue.name))
const node = ref(props.filter)
const duration = ref(0)
const reason = ref('')
const busy = ref<QueueActionName | ''>('')
const error = ref('')
const outcome = ref<{ summary: string; nodes: NodeResult[] } | null>(null)
const errors = ref<QueueError[] | null>(null)
const recorded = ref(true)
const errorsFailed = ref('')

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const problem = computed(() => outcome.value?.nodes.some((n) => n.state !== 'done') ?? false)
const waiting = computed(() =>
  props.queue.nodes
    .filter((n) => !node.value || n.node_id === node.value)
    .reduce((sum, n) => sum + n.messages, 0),
)
const active = computed(() => props.queue.nodes.every((n) => n.status === 'active'))
/** KumoMTA cannot retry a queue without a pool alone. */
const retriesMore = computed(() => !parts.value.tenant)

onMounted(async () => {
  if (!auth.can('mail:read')) return
  try {
    const reply = await fetchQueueErrors(props.queue.name)
    errors.value = reply.data
    recorded.value = reply.recorded
  } catch (e: unknown) {
    errorsFailed.value = text(e)
  }
})

async function run(action: QueueActionName): Promise<void> {
  const where = node.value ? `on ${node.value}` : 'on all nodes'
  const what = props.current ? `the ${waiting.value.toLocaleString()} messages waiting` : 'all mail waiting'
  const question = `Bounce ${what} in ${props.queue.name} ${where}? It is not delivered, and this cannot be undone.`
  if (action === 'bounce' && !(await ask(question, 'Bounce messages'))) return
  const suspend = action === 'suspend'
  busy.value = action
  error.value = ''
  outcome.value = null
  try {
    outcome.value = await runQueueAction({
      action,
      queue: props.queue.name,
      node: node.value || undefined,
      duration_secs: (suspend && duration.value) || undefined,
      reason: (suspend && reason.value.trim()) || undefined,
    })
    emit('changed')
  } catch (e: unknown) {
    error.value = text(e)
  } finally {
    busy.value = ''
  }
}
</script>

<template>
  <aside
    v-focus-trap="{ onClose: () => emit('close') }"
    class="drawer"
    role="dialog"
    aria-modal="true"
    aria-labelledby="queue-title"
  >
    <header class="head">
      <h3 id="queue-title">{{ queue.name }}</h3>
      <button type="button" class="btn-ghost" aria-label="Close" @click="emit('close')">✕</button>
    </header>

    <p v-if="queue.suspension" class="notice">
      Suspended by {{ queue.suspension.by }}
      {{ queue.suspension.until ? `until ${new Date(queue.suspension.until).toLocaleString()}` : 'until resumed' }}<template v-if="queue.suspension.reason">: {{ queue.suspension.reason }}</template>
    </p>
    <p v-else-if="!active" class="notice">
      Suspended outside this page, for example with KumoMTA's own tools.
    </p>

    <table>
      <thead>
        <tr><th scope="col">Node</th><th scope="col">Waiting</th><th scope="col">Status</th></tr>
      </thead>
      <tbody>
        <tr v-for="n in queue.nodes" :key="n.node_id">
          <td>{{ n.node_id }}</td>
          <td>{{ n.messages.toLocaleString() }}</td>
          <td>{{ n.status === 'active' ? 'Active' : 'Suspended' }}</td>
        </tr>
      </tbody>
    </table>

    <form v-if="auth.can('queue:control')" @submit.prevent>
      <label v-if="nodes.length > 1">
        Do it on
        <select v-model="node">
          <option value="">All nodes</option>
          <option v-for="n in nodes" :key="n.node_id" :value="n.node_id">{{ n.node_id }}</option>
        </select>
      </label>
      <div class="pair">
        <label>
          Suspend for
          <select v-model.number="duration">
            <option v-for="d in DURATIONS" :key="d.secs" :value="d.secs">{{ d.label }}</option>
          </select>
        </label>
        <label>Reason (optional) <input v-model="reason" type="text" maxlength="200" /></label>
      </div>
      <div class="buttons">
        <button type="button" :disabled="!!busy" @click="run('suspend')">Suspend</button>
        <button v-if="!active" type="button" class="btn-ghost" :disabled="!!busy" @click="run('resume')">Resume</button>
        <button type="button" class="btn-ghost" :disabled="!!busy" @click="run('retry')">Retry now</button>
        <button type="button" class="btn-danger" :disabled="!!busy" @click="run('bounce')">Bounce waiting mail</button>
      </div>
      <p v-if="retriesMore" class="soft">
        Retry also includes the queues that pools have for {{ parts.domain }}.
      </p>
    </form>

    <p v-if="busy" class="soft" role="status">Waiting for the nodes…</p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <div v-if="outcome" class="outcome" :class="{ problem }" :role="problem ? 'alert' : 'status'">
      <strong>{{ outcome.summary }}</strong>
      <ul>
        <li v-for="n in outcome.nodes" :key="n.node_id">
          {{ n.node_id }}: {{ STATES[n.state] }}<template v-if="n.result"> ({{ n.result }})</template>
        </li>
      </ul>
    </div>

    <QueueMove v-if="auth.can('queue:control') && queue.messages > 0" :queue="queue.name" @changed="emit('changed')" />

    <template v-if="auth.can('mail:read')">
      <h4>Why mail is waiting</h4>
      <p v-if="errorsFailed" class="error" role="alert">{{ errorsFailed }}</p>
      <ul v-else-if="errors?.length" class="answers">
        <li v-for="e in errors" :key="e.response">
          <span>{{ e.response }}</span>
          <span class="soft">{{ e.count.toLocaleString() }} times, last {{ new Date(e.last_at).toLocaleString() }}</span>
        </li>
      </ul>
      <p v-else-if="errors && !recorded" class="soft">
        Failed attempts are not recorded.
        <router-link v-if="auth.can('settings:read')" to="/operations/console">Turn on message details</router-link>
      </p>
      <p v-else-if="errors" class="soft">No attempt failed in the last day.</p>
    </template>
  </aside>
</template>

<style scoped>
.drawer {
  position: fixed;
  z-index: 30;
  top: 0;
  right: 0;
  width: 34rem;
  max-width: 95vw;
  height: 100%;
  padding: 1.5rem;
  overflow: auto;
  border-left: 1px solid var(--color-line);
  background: var(--color-surface);
  box-shadow: -8px 0 24px rgb(0 0 0 / 0.4);
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: start;
  gap: 1rem;
}
.head h3 {
  margin: 0;
  overflow-wrap: anywhere;
}
table {
  width: 100%;
}
form {
  margin-top: 1.25rem;
}
.pair {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  gap: 0 1rem;
}
.buttons + .soft {
  margin: 0.6rem 0 0;
}
.buttons {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem;
  margin-top: 0.5rem;
}
.notice,
.outcome {
  margin: 1rem 0;
  padding: 0.6rem 0.8rem;
  border-left: 3px solid var(--color-success, #28c76f);
  background: var(--color-surface-hover, rgba(115, 103, 240, 0.06));
  overflow-wrap: anywhere;
}
.notice,
.outcome.problem {
  border-left-color: var(--color-warning, #ff9f43);
}
.outcome ul {
  margin: 0.4rem 0 0;
  padding-left: 1.1rem;
}
h4 {
  margin: 1.5rem 0 0.5rem;
}
.answers {
  margin: 0;
  padding: 0;
  list-style: none;
}
.answers li {
  display: grid;
  gap: 0.15rem;
  padding: 0.5rem 0;
  border-bottom: 1px solid var(--color-line);
  overflow-wrap: anywhere;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
</style>
