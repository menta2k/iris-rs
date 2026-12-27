<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, ref } from 'vue'
import PageHeader from '../../components/PageHeader.vue'
import { ApiError } from '../../services/http'
import {
  createWarmup,
  deleteWarmup,
  eventName,
  fetchSendingIps,
  fetchWarmupEvents,
  fetchWarmups,
  fetchWarmupStats,
  moveWarmup,
  parsePlan,
  proposePlan,
  updateWarmup,
  WARMUP_STATUS,
  type SendingIp,
  type Warmup,
  type WarmupEvent,
} from '../../services/sendingIps'
import { useAuthStore } from '../../stores/auth'

const emptyForm = () => ({
  vmta_id: '',
  plan: '',
  auto_resume: false,
  bounce: 5,
  deferral: 20,
  complaint: 0.1,
})

const WAITS = {
  apply: 'Waits until the configuration is applied',
  vmta: 'No effect: the VMTA is off',
  shaping: 'No effect: traffic shaping automation is on',
}

const auth = useAuthStore()
const writable = computed(() => auth.can('vmta:write'))
const warmups = ref<Warmup[] | null>(null)
const sources = ref<SendingIp[]>([])
const sent = ref<Record<string, number | null>>({})
const error = ref('')
const notes = ref<string[]>([])
const busy = ref(false)
/** The warm-up in the drawer; null for a new one, undefined if it is closed. */
const editing = ref<Warmup | null | undefined>(undefined)
const form = ref(emptyForm())
const target = ref(50_000)
const days = ref(30)
const formError = ref('')
const history = ref<{ of: Warmup; events: WarmupEvent[] } | null>(null)

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const nameOf = (w: Warmup): string => w.vmta_name ?? w.ip ?? 'No VMTA'
const running = (w: Warmup): boolean => w.status === 'active' || w.status === 'paused'
/** VMTAs that can be chosen: those without a warm-up that is not completed. */
const free = computed(() => {
  const taken = (warmups.value ?? []).filter((w) => w.status !== 'completed' && w.id !== editing.value?.id)
  return sources.value.filter((s) => !taken.some((w) => w.vmta_id === s.vmta_id))
})
const plan = computed(() => parsePlan(form.value.plan))

function day(w: Warmup): string {
  if (!w.plan.length) return 'Needs a plan'
  if (w.status === 'draft') return `${w.plan.length} days`
  if (w.status === 'completed') return 'No limit any more'
  if (w.waits_for) return WAITS[w.waits_for]
  if (!w.stage_since) return `Day ${w.stage + 1} begins within minutes`
  return `Day ${w.stage + 1} of ${w.plan.length}`
}

async function load(): Promise<void> {
  try {
    const [list, stats, ips] = await Promise.all([fetchWarmups(), fetchWarmupStats(), fetchSendingIps()])
    warmups.value = list
    sent.value = Object.fromEntries(stats.map((s) => [s.id, s.sent_today]))
    sources.value = ips
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
/** Do something, then show the warm-ups as they are now, also after an error. */
async function change(what: () => Promise<unknown>): Promise<void> {
  busy.value = true
  notes.value = []
  let failed = ''
  try {
    const answer = await what()
    if (Array.isArray(answer)) notes.value = answer
  } catch (e: unknown) {
    failed = text(e)
  }
  await load()
  if (failed) error.value = failed
  busy.value = false
}
async function remove(w: Warmup): Promise<void> {
  const effect = running(w) ? ' Its mail is no longer limited.' : ''
  if (!(await ask(`Delete the warm-up of ${nameOf(w)}?${effect}`, 'Delete'))) return
  await change(() => deleteWarmup(w.id))
}
/** Without floating-point leftovers such as 0.10000000000000002. */
const percent = (rate: number): number => Number((rate * 100).toFixed(4))
function edit(w: Warmup | null): void {
  form.value = w
    ? {
        vmta_id: w.vmta_id ?? '',
        plan: w.plan.join(', '),
        auto_resume: w.auto_resume,
        bounce: percent(w.max_bounce_rate),
        deferral: percent(w.max_deferral_rate),
        complaint: percent(w.max_complaint_rate),
      }
    : emptyForm()
  formError.value = ''
  editing.value = w
}
async function propose(): Promise<void> {
  formError.value = ''
  try {
    form.value.plan = (await proposePlan(target.value, days.value)).join(', ')
  } catch (e: unknown) {
    formError.value = text(e)
  }
}
async function save(): Promise<void> {
  if (!plan.value?.length) {
    formError.value = 'Write the messages of each day as whole numbers, separated by commas.'
    return
  }
  const f = form.value
  const body = {
    vmta_id: f.vmta_id,
    plan: plan.value,
    auto_resume: f.auto_resume,
    max_bounce_rate: f.bounce / 100,
    max_deferral_rate: f.deferral / 100,
    max_complaint_rate: f.complaint / 100,
  }
  busy.value = true
  formError.value = ''
  try {
    if (editing.value) await updateWarmup(editing.value.id, body)
    else await createWarmup(body)
    editing.value = undefined
    await load()
  } catch (e: unknown) {
    formError.value = text(e)
  } finally {
    busy.value = false
  }
}
async function show(w: Warmup): Promise<void> {
  try {
    history.value = { of: w, events: await fetchWarmupEvents(w.id) }
  } catch (e: unknown) {
    error.value = text(e)
  }
}
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="IP Warmup"
      description="Lets a new sending address send a little more every day, and pauses when receivers object."
    >
      <template #actions>
        <button v-if="writable" type="button" @click="edit(null)">Add warm-up</button>
      </template>
    </PageHeader>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <ul v-if="notes.length" class="card notes" role="status">
      <li v-for="n in notes" :key="n">{{ n }}</li>
    </ul>
    <p v-if="!warmups && !error" class="soft">Loading warm-ups…</p>
    <p v-else-if="warmups && !warmups.length" class="soft">
      No address is being warmed up. A new address that sends a lot at once is often refused.
    </p>
    <div v-else-if="warmups" class="scroll">
      <table>
        <thead>
          <tr>
            <th scope="col">VMTA</th>
            <th scope="col">State</th>
            <th scope="col">Progress</th>
            <th scope="col" class="num">Messages a day</th>
            <th scope="col" class="num" title="Attempts since the day began, by full hours">Sent today</th>
            <th scope="col"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="w in warmups" :key="w.id">
            <td>
              <router-link v-if="w.vmta_id" :to="`/outbound/sending-ips/${w.vmta_id}`">{{ nameOf(w) }}</router-link>
              <template v-else>{{ nameOf(w) }}</template>
              <span v-if="w.vmta_name" class="soft sub">{{ w.ip }}</span>
            </td>
            <td class="state">
              <span :class="['badge', WARMUP_STATUS[w.status][1]]">{{ WARMUP_STATUS[w.status][0] }}</span>
              <span v-if="w.status === 'paused'" class="soft sub">{{ w.pause_reason ?? 'By a person' }}</span>
            </td>
            <td>{{ day(w) }}</td>
            <td class="num">{{ running(w) ? (w.daily_limit?.toLocaleString() ?? '—') : '—' }}</td>
            <td class="num">{{ sent[w.id]?.toLocaleString() ?? '—' }}</td>
            <td class="actions">
              <template v-if="writable">
                <button v-if="w.status === 'draft' && w.plan.length && w.vmta_id" type="button" class="btn-ghost" :disabled="busy" @click="change(() => moveWarmup(w.id, 'start'))">Start</button>
                <button v-if="w.status === 'active'" type="button" class="btn-ghost" :disabled="busy" @click="change(() => moveWarmup(w.id, 'pause'))">Pause</button>
                <button v-if="w.paused_by_iris && w.auto_resume" type="button" class="btn-ghost" :disabled="busy" @click="change(() => moveWarmup(w.id, 'pause'))">Keep paused</button>
                <button v-if="w.status === 'paused'" type="button" class="btn-ghost" :disabled="busy" @click="change(() => moveWarmup(w.id, 'resume'))">Resume</button>
                <button v-if="w.status !== 'completed'" type="button" class="btn-ghost" @click="edit(w)">Edit</button>
              </template>
              <button type="button" class="btn-ghost" @click="show(w)">History</button>
              <button v-if="writable" type="button" class="btn-ghost" :disabled="busy" @click="remove(w)">Delete</button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <div class="card">
      <h3>How it works</h3>
      <ul>
        <li>The VMTA takes no more than the day's number of messages. The rest goes through the other VMTAs of its group, or waits if there is none.</li>
        <li>The first day begins when the configuration is applied. Later days need no Apply.</li>
        <li>Iris pauses and goes one day back when a blocklist has the address, or when too much mail bounces, is deferred or is complained about.</li>
        <li>A paused warm-up keeps the number of its day.</li>
      </ul>
    </div>

    <aside
      v-if="editing !== undefined"
      v-focus-trap="{ onClose: () => (editing = undefined) }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      aria-labelledby="warmup-title"
    >
      <h3 id="warmup-title">{{ editing ? 'Edit warm-up' : 'Add warm-up' }}</h3>
      <form @submit.prevent="save">
        <label>
          VMTA
          <select v-model="form.vmta_id" required :disabled="!!editing && running(editing)">
            <option value="" disabled>Choose a VMTA</option>
            <option v-for="s in free" :key="s.vmta_id" :value="s.vmta_id">{{ s.name }} ({{ s.ip }})</option>
          </select>
        </label>
        <fieldset>
          <legend>Propose a plan</legend>
          <label>Messages on the last day <input v-model.number="target" type="number" min="1" /></label>
          <label>Days <input v-model.number="days" type="number" min="1" max="90" /></label>
          <button type="button" class="btn-ghost" @click="propose">Propose</button>
        </fieldset>
        <label>
          Messages of each day
          <textarea v-model="form.plan" rows="4" required aria-describedby="plan-help"></textarea>
        </label>
        <p id="plan-help" class="soft">
          Separated by commas; a day never has fewer than the one before.
          <template v-if="plan?.length">This is a plan of {{ plan.length }} {{ plan.length === 1 ? 'day' : 'days' }}.</template>
        </p>
        <fieldset>
          <legend>Pause above, in 24 hours</legend>
          <label>Bounced (%) <input v-model.number="form.bounce" type="number" min="0.01" max="100" step="0.01" required /></label>
          <label>Deferred (%) <input v-model.number="form.deferral" type="number" min="0.01" max="100" step="0.01" required /></label>
          <label>Complaints (%) <input v-model.number="form.complaint" type="number" min="0.01" max="100" step="0.01" required /></label>
        </fieldset>
        <label class="check">
          <input v-model="form.auto_resume" type="checkbox" /> Go on by itself after 48 good hours
        </label>
        <p v-if="formError" class="error" role="alert">{{ formError }}</p>
        <div class="buttons">
          <button type="submit" :disabled="busy">Save</button>
          <button type="button" class="btn-ghost" @click="editing = undefined">Cancel</button>
        </div>
      </form>
    </aside>

    <aside
      v-if="history"
      v-focus-trap="{ onClose: () => (history = null) }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      aria-labelledby="history-title"
    >
      <h3 id="history-title">History of {{ nameOf(history.of) }}</h3>
      <ol class="events">
        <li v-for="(e, i) in history.events" :key="i">
          <strong>{{ eventName(e.kind) }}</strong> on day {{ e.stage + 1 }}
          <span class="soft sub">{{ new Date(e.at).toLocaleString() }}, {{ e.actor ?? 'Iris' }}</span>
          <span v-if="e.detail" class="sub">{{ e.detail }}</span>
        </li>
      </ol>
      <div class="buttons">
        <button type="button" class="btn-ghost" @click="history = null">Close</button>
      </div>
    </aside>
  </section>
</template>

<style scoped>
.scroll {
  position: relative; /* keeps the hidden labels inside */
  overflow-x: auto;
  margin-bottom: 1.5rem;
}
table {
  width: 100%;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.state {
  min-width: 11rem;
}
.actions {
  white-space: nowrap;
  text-align: right;
}
.actions button + button {
  margin-left: 0.4rem;
}
.card ul {
  padding-left: 1.2rem;
  list-style: disc;
}
.card h3 {
  margin-top: 0;
}
.notes {
  margin-bottom: 1.5rem;
  padding-left: 2rem;
}
.sub {
  display: block;
}
fieldset {
  display: grid;
  gap: 0.5rem;
  margin: 0;
  border: 1px solid var(--color-line);
  border-radius: 0.5rem;
}
.events {
  display: grid;
  gap: 0.75rem;
  margin: 0 0 1rem;
  padding: 0;
  list-style: none;
  overflow-wrap: anywhere;
}
.check {
  display: flex;
  gap: 0.5rem;
  align-items: center;
}
.check input {
  width: auto;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.85rem;
}
</style>
