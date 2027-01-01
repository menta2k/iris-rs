<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import WarmupControls from '../../components/WarmupControls.vue'
import { ask } from '../../services/feedback'
import {
  createWarmup, deleteWarmup, fetchSendingIps, fetchWarmupEvents, fetchWarmups, fetchWarmupStats,
  moveWarmup, parsePlan, proposePlan, runningWarmup, selectWarmups, sourceId, updateWarmup,
  warmupMatches, warmupName, type SendingIp, type Warmup, type WarmupAction, type WarmupEvent,
} from '../../services/sendingIps'
import { useAuthStore } from '../../stores/auth'

const props = defineProps<{ vmtaId?: string }>()
const emit = defineEmits<{ changed: [] }>()
const route = useRoute()
const auth = useAuthStore()
const rawVmta = computed(() => props.vmtaId ?? route.query.vmta_id)
const rawSchedule = computed(() => props.vmtaId ? undefined : route.query.schedule)
const vmta = computed(() => sourceId(rawVmta.value))
const scoped = computed(() => rawVmta.value !== undefined || rawSchedule.value !== undefined)
const writable = computed(() => auth.can('vmta:write'))
const warmups = ref<Warmup[] | null>(null)
const sources = ref<SendingIp[] | null>(null)
const sent = ref<Record<string, number | null>>({})
const partial = ref(false)
const error = ref('')
const notes = ref<string[]>([])
const busy = ref(false)
/** Null opens a new schedule. Undefined closes the editor. */
const editing = ref<Warmup | null | undefined>(undefined)
const emptyForm = () => ({ vmta_id: vmta.value ?? '', plan: '', auto_resume: false, bounce: 5, deferral: 20, complaint: 0.1 })
const form = ref(emptyForm())
const target = ref(50_000)
const days = ref(30)
const formError = ref('')
const history = ref<{ id: string; events: WarmupEvent[] } | null>(null)
const shown = computed(() => selectWarmups(warmups.value ?? [], rawVmta.value, rawSchedule.value))
const sourceById = computed(() => new Map(sources.value?.map(source => [source.vmta_id, source])))
const source = computed(() => vmta.value ? sourceById.value.get(vmta.value) : undefined)
const sourceMissing = computed(() => rawVmta.value !== undefined && (!vmta.value || (sources.value !== null && !source.value)))
const free = computed(() => {
  const taken = (warmups.value ?? []).filter(w => w.status !== 'completed' && w.id !== editing.value?.id)
  return (sources.value ?? []).filter(s =>
    (rawVmta.value === undefined || s.vmta_id === vmta.value) && !taken.some(w => w.vmta_id === s.vmta_id),
  )
})
const canAdd = computed(() => writable.value && warmups.value !== null && free.value.length > 0 && rawSchedule.value === undefined)
const plan = computed(() => parsePlan(form.value.plan))
const text = (e: unknown): string => e instanceof Error ? e.message : 'Request failed'
const stale = () => new Error('The warm-up changed. Review the refreshed selection and try again.')
let generation = 0

async function load(): Promise<void> {
  const turn = generation
  const [list, stats, ips] = await Promise.allSettled([fetchWarmups(), fetchWarmupStats(), fetchSendingIps()])
  if (turn !== generation) return
  warmups.value = list.status === 'fulfilled' ? list.value : null
  sources.value = ips.status === 'fulfilled' ? ips.value : null
  sent.value = stats.status === 'fulfilled' ? Object.fromEntries(stats.value.map(s => [s.id, s.sent_today])) : {}
  partial.value = stats.status === 'rejected' || ips.status === 'rejected'
  error.value = list.status === 'rejected' ? text(list.reason) : ''
}

async function current(w: Warmup, turn: number): Promise<void> {
  const list = await fetchWarmups()
  const match = selectWarmups(list, rawVmta.value, rawSchedule.value).find(item => item.id === w.id)
  if (turn !== generation || !warmupMatches(w, match)) throw stale()
}

/** Restore the current selection even if a request is rejected. */
async function change(w: Warmup, what: () => Promise<unknown>, turn = generation): Promise<void> {
  if (!writable.value || busy.value || turn !== generation) return
  busy.value = true
  notes.value = []
  let failed = ''
  try {
    await current(w, turn)
    const result = await what()
    if (turn === generation && Array.isArray(result)) notes.value = result
  } catch (e: unknown) {
    failed = text(e)
  }
  if (turn === generation) {
    await load()
    if (failed) error.value = failed
    emit('changed')
    busy.value = false
  }
}

function move(w: Warmup, action: WarmupAction): void {
  if (w.vmta_id && sourceById.value.has(w.vmta_id)) void change(w, () => moveWarmup(w, action))
}

async function remove(w: Warmup): Promise<void> {
  const turn = generation
  const effect = runningWarmup(w) ? ' Its mail is no longer limited.' : ''
  if (await ask(`Delete the warm-up of ${warmupName(w)}?${effect}`, 'Delete')) {
    await change(w, () => deleteWarmup(w), turn)
  }
}

/** Without floating-point leftovers such as 0.10000000000000002. */
const percent = (rate: number): number => Number((rate * 100).toFixed(4))
function edit(w: Warmup | null): void {
  form.value = w ? {
    vmta_id: w.vmta_id ?? vmta.value ?? '',
    plan: w.plan.join(', '),
    auto_resume: w.auto_resume,
    bounce: percent(w.max_bounce_rate),
    deferral: percent(w.max_deferral_rate),
    complaint: percent(w.max_complaint_rate),
  } : emptyForm()
  formError.value = ''
  editing.value = w
}
async function propose(): Promise<void> {
  const draft = form.value
  formError.value = ''
  try {
    const proposed = await proposePlan(target.value, days.value)
    if (form.value === draft && editing.value !== undefined) form.value.plan = proposed.join(', ')
  } catch (e: unknown) {
    if (form.value === draft) formError.value = text(e)
  }
}
async function save(): Promise<void> {
  if (!writable.value || busy.value) return
  if (!plan.value?.length) {
    formError.value = 'Write the messages of each day as whole numbers, separated by commas.'
    return
  }
  const f = form.value
  const body = {
    vmta_id: f.vmta_id, plan: plan.value, auto_resume: f.auto_resume,
    max_bounce_rate: f.bounce / 100, max_deferral_rate: f.deferral / 100, max_complaint_rate: f.complaint / 100,
  }
  const turn = generation
  const snapshot = editing.value
  busy.value = true
  formError.value = ''
  try {
    const ips = await fetchSendingIps()
    if (turn !== generation) return
    if (!sourceId(body.vmta_id) || !ips.some(ip => ip.vmta_id === body.vmta_id) ||
      (rawVmta.value !== undefined && body.vmta_id !== vmta.value)) throw new Error('The selected VMTA is unavailable.')
    if (snapshot) {
      await current(snapshot, turn)
      await updateWarmup(snapshot, body)
    } else await createWarmup(body)
    if (turn === generation) editing.value = undefined
  } catch (e: unknown) {
    if (turn === generation) {
      formError.value = text(e)
      error.value = ''
    }
  } finally {
    if (turn === generation) {
      await load()
      emit('changed')
      busy.value = false
    }
  }
}
async function show(w: Warmup): Promise<void> {
  const turn = generation
  try {
    await current(w, turn)
    const events = await fetchWarmupEvents(w.id)
    if (turn === generation) history.value = { id: w.id, events }
  } catch (e: unknown) {
    if (turn === generation) {
      await load()
      error.value = text(e)
    }
  }
}
watch([rawVmta, rawSchedule], () => {
  generation++
  editing.value = undefined
  history.value = null
  notes.value = []
  busy.value = false
  void load()
})
onUnmounted(() => { generation++ })
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      v-if="!vmtaId"
      title="IP Warmup"
      description="Lets a new sending address send a little more every day, and pauses when receivers object."
    >
      <template #actions>
        <button v-if="canAdd" type="button" :disabled="busy" @click="edit(null)">Add warm-up</button>
      </template>
    </PageHeader>
    <div v-else class="warmup-header">
      <h3>Warm-up</h3>
      <button v-if="canAdd" type="button" :disabled="busy" @click="edit(null)">Add warm-up</button>
    </div>
    <p v-if="scoped && !vmtaId">
      <RouterLink to="/outbound/warmup">All warm-ups</RouterLink>
      <span v-if="source"> · {{ source.name }} ({{ source.ip }})</span>
    </p>
    <p v-if="partial" class="soft" role="status">Some source or delivery data is unavailable.</p>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <ul v-if="notes.length" class="card notes" role="status">
      <li v-for="n in notes" :key="n">{{ n }}</li>
    </ul>
    <p v-if="!warmups && !error" class="soft">Loading warm-ups…</p>
    <p v-else-if="sourceMissing" class="soft" role="status">The selected VMTA is unavailable.</p>
    <p v-else-if="warmups && !shown.length" class="soft" role="status">
      {{ rawSchedule !== undefined ? 'This warm-up is no longer available for the selection.'
        : rawVmta !== undefined ? 'No warm-up is assigned to this VMTA.' : 'There are no warm-up schedules.' }}
    </p>
    <div v-else-if="shown.length" class="scroll">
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
          <WarmupControls v-for="w in shown" :key="w.id" :schedule="w" :writable="writable"
            :busy="busy" :source-available="!!(w.vmta_id && sourceById.has(w.vmta_id))"
            :source-enabled="!!(w.vmta_id && sourceById.get(w.vmta_id)?.enabled)"
            :embedded="!!vmtaId" :sent-today="sent[w.id]" :events="history?.id === w.id ? history.events : undefined"
            @move="move(w, $event)" @edit="edit(w)" @history="show(w)" @close-history="history = null" @remove="remove(w)" />
        </tbody>
      </table>
    </div>

    <div v-if="!vmtaId" class="card">
      <h3>How it works</h3>
      <ul>
        <li>The VMTA takes no more than the day's number of messages. The rest goes through the other VMTAs of its group, or waits if there is none.</li>
        <li>The first day begins when the configuration is applied. Later days need no Apply.</li>
        <li>Iris pauses and goes one day back when a blocklist has the address, or when too much mail bounces, is deferred or is complained about.</li>
        <li>A paused warm-up keeps the number of its day.</li>
      </ul>
    </div>

    <aside
      v-if="writable && editing !== undefined"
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
          <select v-model="form.vmta_id" required :disabled="!!vmta || !!editing && runningWarmup(editing)">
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
.warmup-header { display: flex; flex-wrap: wrap; align-items: baseline; justify-content: space-between; gap: .75rem; }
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
fieldset {
  display: grid;
  gap: 0.5rem;
  margin: 0;
  border: 1px solid var(--color-line);
  border-radius: 0.5rem;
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
