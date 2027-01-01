<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import PolicyTestDrawer from '../../components/PolicyTestDrawer.vue'
import PolicyTestList from '../../components/PolicyTestList.vue'
import SimulationResult from '../../components/SimulationResult.vue'
import { listVersions } from '../../services/configHistory'
import { ApiError } from '../../services/http'
import { listResource } from '../../services/outbound'
import { fetchSendingIps, type SendingIp } from '../../services/sendingIps'
import {
  headerLines,
  parseHeaders,
  parseLookupSource,
  parseLookupTarget,
  simulate,
  targetName,
  type PolicyTest,
  type RunReply,
  type SimulatedMessage,
  type SpamResult,
  type Target,
} from '../../services/simulator'
import { useAuthStore } from '../../stores/auth'

const VERSIONS = 20

interface ListenerChoice {
  name: string
  bind: string
  port: number
  enabled: boolean
}

const auth = useAuthStore()
const route = useRoute()
const writable = computed(() => auth.can('routing:write'))
const form = ref({
  sender: '',
  recipient: '',
  headers: '',
  client_ip: '',
  listener: '',
  login: '',
  spam_result: 'clean' as SpamResult,
})
const requestedVersion = computed(() => auth.can('vmta:read') ? parseLookupTarget(route?.query.version) : null)
const first = ref<Target>(requestedVersion.value ?? 'active')
const second = ref<Target | ''>('pending')
const node = ref('')
const sources = ref<SendingIp[]>([])
const requestedSource = computed(() => auth.can('vmta:read') ? parseLookupSource(route?.query.vmta_id) : null)
const chosenSource = ref(requestedSource.value ?? '')
const missingVersion = ref(false)
const sourceLink = computed(() => sources.value.find(source => source.vmta_id === chosenSource.value))
const versions = ref<number[]>([])
const listeners = ref<ListenerChoice[]>([])
const nodes = ref<string[]>([])
/** What was simulated last. */
const shown = ref<{ message: SimulatedMessage; reply: RunReply } | null>(null)
const opened = ref<PolicyTest | null>(null)
const saving = ref(false)
const error = ref('')
const busy = ref(false)
const list = ref<{ load: () => Promise<void> } | null>(null)
/** Counts what was asked, so that a late answer is not shown for something else. */
let latest = 0
let request: AbortController | undefined
const recipient = ref<HTMLInputElement | null>(null)

const targets = computed<Target[]>(() => [...new Set<Target>([
  'active', 'pending', ...versions.value,
  ...(typeof first.value === 'number' ? [first.value] : []),
  ...(typeof second.value === 'number' ? [second.value] : []),
])])
const sourceMissing = computed(() => !!chosenSource.value && !sourceLink.value)
watch(requestedVersion, next => { first.value = next ?? 'active' })
watch(requestedSource, next => { chosenSource.value = next ?? '' })

function invalidate(): void {
  latest++
  request?.abort()
  request = undefined
  shown.value = null
  saving.value = false
  error.value = ''
  missingVersion.value = false
  busy.value = false
}
watch([form, first, second, node, chosenSource], invalidate, { deep: true })
onUnmounted(invalidate)
/** A saved test can name a listener that is gone. */
const missingListener = computed(() => {
  const chosen = form.value.listener
  return chosen && !listeners.value.some((l) => `${l.bind}:${l.port}` === chosen) ? chosen : ''
})
/** Of the configuration that is not applied yet, if it was simulated. */
const proposed = computed(() => {
  const results = shown.value?.reply.results ?? []
  return (results.find((r) => r.target === 'pending') ?? results[0])?.result ?? null
})

function message(): SimulatedMessage | null {
  const f = form.value
  const headers = parseHeaders(f.headers)
  if (!headers) return null
  return {
    sender: f.sender.trim(),
    recipient: f.recipient.trim(),
    headers,
    client_ip: f.client_ip.trim() || null,
    listener: f.listener || null,
    login: f.login.trim() || null,
    spam_result: f.spam_result,
  }
}

async function run(): Promise<void> {
  const described = message()
  invalidate()
  if (!described) {
    error.value = 'Write one header a line, such as “Subject: Hello”.'
    return
  }
  const chosen = second.value === '' ? [first.value] : [first.value, second.value]
  if (new Set(chosen).size !== chosen.length) {
    error.value = 'Choose different configurations to compare.'
    return
  }
  const turn = latest
  const controller = new AbortController()
  request = controller
  busy.value = true
  try {
    const reply = await simulate(described, chosen, node.value, {
      sourceId: chosenSource.value || undefined,
      signal: controller.signal,
    })
    if (turn === latest) shown.value = { message: described, reply }
  } catch (e: unknown) {
    if (turn !== latest) return
    error.value = e instanceof ApiError ? e.message : 'Request failed'
    missingVersion.value = e instanceof ApiError && e.status === 404 && chosen.some(target => typeof target === 'number')
  } finally {
    if (turn === latest) {
      busy.value = false
      request = undefined
    }
  }
}

function useActive(): void {
  first.value = 'active'
  if (typeof second.value === 'number' || second.value === 'active') second.value = ''
}

async function use(test: PolicyTest): Promise<void> {
  const m = test.message
  form.value = {
    sender: m.sender,
    recipient: m.recipient,
    headers: headerLines(m.headers),
    client_ip: m.client_ip ?? '',
    listener: m.listener ?? '',
    login: m.login ?? '',
    spam_result: m.spam_result,
  }
  invalidate()
  opened.value = test
  await nextTick()
  recipient.value?.focus()
}

function forget(id: string): void {
  if (opened.value?.id === id) opened.value = null
}

async function saved(test: PolicyTest): Promise<void> {
  saving.value = false
  opened.value = test
  await list.value?.load()
}

/** The choices are a help only, so the page works without them. */
async function choices(): Promise<void> {
  if (auth.can('vmta:read')) {
    listVersions(1, VERSIONS).then(
      (r) => (versions.value = r.data.filter((v) => !v.active).map((v) => v.version)),
      () => undefined,
    )
    fetchSendingIps().then(
      result => (sources.value = result), () => undefined,
    )
    listResource<ListenerChoice>('/listeners').then(
      (l) => (listeners.value = l.filter((x) => x.enabled)),
      () => undefined,
    )
  }
  if (auth.can('cluster:read')) {
    listResource<{ node_id: string }>('/cluster/nodes').then(
      (n) => (nodes.value = n.map((x) => x.node_id)),
      () => undefined,
    )
  }
}
onMounted(choices)
</script>

<template>
  <section class="page">
    <PageHeader
      title="Policy Simulator"
      description="Shows what KumoMTA would do with a message, and why. Nothing is sent."
    />
    <form class="card form" @submit.prevent="run">
      <div class="fields">
        <label>Recipient <input ref="recipient" v-model="form.recipient" type="text" required placeholder="name@example.com" /></label>
        <label>Sender (empty for a bounce) <input v-model="form.sender" type="text" placeholder="news@example.com" /></label>
        <label>
          Comes in through
          <select v-model="form.listener">
            <option value="">The first listener</option>
            <option v-for="l in listeners" :key="`${l.bind}:${l.port}`" :value="`${l.bind}:${l.port}`">
              {{ l.name }} ({{ l.bind }}:{{ l.port }})
            </option>
            <option v-if="missingListener" :value="missingListener">{{ missingListener }}</option>
          </select>
        </label>
        <label>Client address (empty: this server) <input v-model="form.client_ip" type="text" placeholder="203.0.113.5" /></label>
        <label>Logged in as (empty: no login) <input v-model="form.login" type="text" autocomplete="off" /></label>
        <label>
          Spam scan says
          <select v-model="form.spam_result">
            <option value="clean">No spam</option>
            <option value="suspicious">Suspicious</option>
            <option value="spam">Spam</option>
          </select>
        </label>
      </div>
      <label>
        Headers, one a line
        <textarea v-model="form.headers" rows="3" placeholder="From: News &lt;news@example.com&gt;" />
      </label>
      <div class="fields">
        <label>
          Configuration
          <select v-model="first">
            <option v-for="t in targets" :key="t" :value="t">{{ targetName(t) }}</option>
          </select>
        </label>
        <label>
          Compare with
          <select v-model="second">
            <option value="">Nothing</option>
            <option v-for="t in targets" :key="t" :value="t">{{ targetName(t) }}</option>
          </select>
        </label>
        <label v-if="nodes.length">
          Node
          <select v-model="node">
            <option value="">The one that answers</option>
            <option v-for="n in nodes" :key="n" :value="n">{{ n }}</option>
          </select>
        </label>
      </div>
      <label v-if="auth.can('vmta:read') && (sources.length || chosenSource)">
        Source to inspect
        <select v-model="chosenSource">
          <option value="">All candidates</option>
          <option v-for="source in sources" :key="source.vmta_id" :value="source.vmta_id">{{ source.name }} ({{ source.ip }})</option>
          <option v-if="sourceMissing" :value="chosenSource">Unavailable source</option>
        </select>
      </label>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <div class="buttons">
        <button v-if="missingVersion" type="button" class="btn-ghost" @click="useActive">Use active configuration</button>
        <button type="submit" :disabled="busy">{{ busy ? 'Simulating…' : 'Simulate' }}</button>
        <button v-if="writable && shown" type="button" class="btn-ghost" @click="saving = true">Save as test</button>
      </div>
    </form>

    <SimulationResult v-if="shown" :reply="shown.reply" />
    <p v-if="shown && sourceLink && auth.can('vmta:read')">
      <RouterLink :to="{ name: 'sending-source', params: { id: sourceLink.vmta_id } }">Current source limits</RouterLink>
    </p>
    <PolicyTestList ref="list" :writable="writable" @use="use" @deleted="forget" />

    <PolicyTestDrawer
      v-if="saving && shown"
      :message="shown.message"
      :result="proposed"
      :from="opened"
      @close="saving = false"
      @saved="saved"
    />
  </section>
</template>

<style scoped>
.page {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1.25rem;
}
.form {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1rem;
}
.fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(15rem, 100%), 1fr));
  gap: 1rem;
}
.form p {
  margin: 0;
}
textarea {
  width: 100%;
  font-family: monospace;
}
.buttons {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem;
}
</style>
