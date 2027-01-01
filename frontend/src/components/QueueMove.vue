<script setup lang="ts">
import { computed, ref } from 'vue'
import { ask } from '../services/feedback'
import { ApiError } from '../services/http'
import {
  fetchMoveOptions,
  moveWaitingMail,
  type MoveOptions,
  type MoveSource,
  type QueueMove,
} from '../services/queueMoves'

const props = defineProps<{ queue: string }>()
const emit = defineEmits<{ changed: [] }>()

const options = ref<MoveOptions | null>(null)
/** The provider of the queue, which does not change with the choice below. */
const provider = ref<MoveOptions['provider']>(null)
const wholeProvider = ref(false)
const target = ref('')
const reason = ref('')
const loading = ref(false)
const moving = ref(false)
const error = ref('')
const outcome = ref<QueueMove | null>(null)
const opened = ref(false)

function open(): void {
  opened.value = true
  void load()
}

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const source = computed<MoveSource>(() =>
  wholeProvider.value && provider.value ? { provider: provider.value.key } : { queue: props.queue },
)
const movable = computed(() => options.value?.queues.filter((q) => q.movable) ?? [])
const kept = computed(() => options.value?.queues.filter((q) => !q.movable) ?? [])
const usable = computed(() => options.value?.targets.filter((t) => t.usable) ?? [])
const unusable = computed(() => options.value?.targets.filter((t) => !t.usable) ?? [])
const ready = computed(
  () =>
    !!target.value && !options.value?.blocked && movable.value.length > 0 && !moving.value && !loading.value,
)
/** Only the answer to the latest question counts. */
let asked = 0

/** What is shown is always for the source that would be moved, or nothing is shown. */
async function load(): Promise<void> {
  const mine = ++asked
  loading.value = true
  error.value = ''
  options.value = null
  try {
    const reply = await fetchMoveOptions(source.value)
    if (mine !== asked) return
    options.value = reply
    if (reply.provider) provider.value = reply.provider
    if (!reply.targets.some((t) => t.usable && t.name === target.value)) target.value = ''
  } catch (e: unknown) {
    if (mine === asked) error.value = text(e)
  } finally {
    if (mine === asked) loading.value = false
  }
}

async function move(): Promise<void> {
  const found = options.value
  if (!found || !ready.value) return
  const what = `${found.messages.toLocaleString()} waiting messages in ${movable.value.length} ${movable.value.length === 1 ? 'queue' : 'queues'}`
  const question = `Move ${what} to ${target.value}? They are sent from its addresses at once. Mail that arrives later follows the routing rules as before.`
  if (!(await ask(question, 'Move mail'))) return
  moving.value = true
  error.value = ''
  outcome.value = null
  try {
    outcome.value = await moveWaitingMail({
      ...source.value,
      target: target.value,
      reason: reason.value.trim() || undefined,
    })
    emit('changed')
    // The numbers of the nodes are older than the move.
    options.value = null
    opened.value = false
  } catch (e: unknown) {
    error.value = text(e)
  } finally {
    moving.value = false
  }
}
</script>

<template>
  <section class="move">
    <h4>Move waiting mail to another group</h4>
    <button v-if="!opened" type="button" class="btn-ghost" @click="open">Choose a group…</button>
    <p v-if="loading" class="soft" role="status">Loading…</p>
    <label v-if="opened && provider" class="check">
      <input v-model="wholeProvider" type="checkbox" :disabled="moving" @change="load" />
      Also the waiting mail for the other domains of {{ provider.name }}
    </label>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <form v-if="options" @submit.prevent="move">
      <p class="soft">
        Use this when a receiver defers mail from the addresses of
        {{ options.group ? `the group ${options.group}` : 'this queue' }}. The mail that is waiting now is sent
        from the other group at once. To send new mail there too, add a routing rule.
      </p>
      <p v-if="options.blocked" class="notice" role="alert">Nothing can be moved now: {{ options.blocked }}.</p>
      <p v-else-if="!movable.length" class="notice" role="status">
        {{ kept[0]?.why_not ?? 'No mail is waiting there' }}.
      </p>
      <template v-else>
        <p>
          <strong>{{ options.messages.toLocaleString() }}</strong>
          {{ options.messages === 1 ? 'message' : 'messages' }} in
          {{ movable.length }} {{ movable.length === 1 ? 'queue' : 'queues' }} would move<template v-if="movable.length > 1">:
            {{ movable.map((q) => q.queue).join(', ') }}</template>.
        </p>
        <p v-for="q in kept" :key="q.queue" class="soft">{{ q.queue }} stays: {{ q.why_not }}.</p>
        <div class="pair">
          <label>
            Move to
            <select v-model="target" required>
              <option value="" disabled>Choose a group or VMTA</option>
              <option v-for="t in usable" :key="t.name" :value="t.name">
                {{ t.name }}{{ t.kind === 'vmta' ? ' (one VMTA)' : '' }}
              </option>
            </select>
          </label>
          <label>Reason (optional) <input v-model="reason" type="text" maxlength="200" /></label>
        </div>
        <details v-if="unusable.length">
          <summary class="soft">{{ unusable.length }} cannot be used</summary>
          <ul class="soft">
            <li v-for="t in unusable" :key="t.name">{{ t.name }}: {{ t.why_not }}</li>
          </ul>
        </details>
        <div class="buttons">
          <button type="submit" :disabled="!ready">{{ moving ? 'Moving…' : 'Move waiting mail' }}</button>
        </div>
      </template>
    </form>

    <p v-if="moving" class="soft" role="status">Waiting for the nodes and counting what arrived…</p>
    <div
      v-if="outcome"
      class="outcome"
      :class="{ problem: outcome.state !== 'done' }"
      :role="outcome.state === 'done' ? 'status' : 'alert'"
    >
      <strong>{{ outcome.summary }}</strong>
      <ul v-if="outcome.queues.length > 1 || outcome.state !== 'done'">
        <li v-for="q in outcome.queues" :key="q.queue">
          {{ q.queue }}: {{ q.arrived }} of {{ q.found }} arrived<template v-for="n in q.nodes.filter((n) => n.result)" :key="n.node"> ({{ n.node }}: {{ n.result }})</template>
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.move {
  margin-top: 1.5rem;
}
h4 {
  margin: 0 0 0.5rem;
}
.pair {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  gap: 0 1rem;
}
.check {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  margin: 0.5rem 0;
}
.check input {
  width: auto;
  margin: 0;
}
.buttons {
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
.outcome ul,
details ul {
  margin: 0.4rem 0 0;
  padding-left: 1.1rem;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
</style>
