<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useViewQuery } from '../../composables/useViewQuery'
import PageHeader from '../../components/PageHeader.vue'
import { testBounceRules, type RuleTest } from '../../services/bounceRules'
import { ApiError } from '../../services/http'
import {
  fetchCauseEvents,
  fetchCauses,
  saveCausePolicy,
  targetText,
  type CauseEvent,
  type CauseMode,
  type CausePolicy,
  type CauseRow,
} from '../../services/suppressionCauses'
import { useAuthStore } from '../../stores/auth'

const DAY = 86_400
const MODES: Record<CauseMode, string> = {
  on: 'On: suppress',
  watch: 'Watch: only show what would be suppressed',
  off: 'Off: as before this page existed',
}
const DURATIONS = [
  { label: '1 day', secs: DAY },
  { label: '3 days', secs: 3 * DAY },
  { label: '7 days', secs: 7 * DAY },
  { label: '14 days', secs: 14 * DAY },
  { label: '30 days', secs: 30 * DAY },
  { label: '90 days', secs: 90 * DAY },
  { label: '1 year', secs: 365 * DAY },
  { label: 'For good', secs: 0 },
]
const MAX_STEPS = 3

const auth = useAuthStore()
const writable = computed(() => auth.can('suppression:write'))
const causes = ref<CauseRow[] | null>(null)
const chosen = useViewQuery().get('cause')
const visibleCauses = computed(() => (causes.value ?? []).filter(cause => !chosen || cause.cause === chosen))
const days = ref(7)
const events = ref<CauseEvent[]>([])
const error = ref('')
const notice = ref('')
const busy = ref(false)
const editing = ref<CauseRow | null>(null)
const form = ref<CausePolicy>({ mode: 'off', threshold: 1, period_secs: null, durations: [30 * DAY] })
/** The period of the form in hours. */
const hours = ref(72)
const formError = ref('')
const answer = ref('')
const result = ref<RuleTest | null>(null)
const testError = ref('')

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const labelOf = (cause: string): string => causes.value?.find((c) => c.cause === cause)?.label ?? cause

/** What the policy does, in one sentence. */
function effect(row: CauseRow): string {
  if (!row.policy) {
    return row.cause === 'unknown' ? 'Decided as before, by Global settings and your bounce rules' : 'Never suppresses the recipient'
  }
  const what = row.cause === 'domain_missing' ? 'the whole domain' : 'the address'
  const how = row.policy.description ?? ''
  if (row.policy.mode === 'on') return `Suppress ${what} ${how}`
  if (row.policy.mode === 'watch') return `Only watch: ${how}`
  return 'Off: decided as before'
}
/** The durations a step can have; a value set through the API need not be one of ours. */
function choices(index: number): { label: string; secs: number }[] {
  const last = index === form.value.durations.length - 1
  const secs = form.value.durations[index]
  const known = DURATIONS.filter((d) => d.secs !== 0 || last)
  return known.some((d) => d.secs === secs) ? known : [...known, { label: `${secs} seconds`, secs }]
}
const stepName = (index: number): string => ['The first time', 'The second time', 'Every later time'][index]

async function load(): Promise<void> {
  try {
    const [list, recent] = await Promise.all([fetchCauses(), fetchCauseEvents()])
    causes.value = list.causes
    days.value = list.days
    events.value = recent
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
function edit(row: CauseRow): void {
  if (!row.policy) return
  const { mode, threshold, period_secs, durations } = row.policy
  form.value = { mode, threshold, period_secs, durations: [...durations] }
  // Not rounded: a period set through the API must survive a change of the mode.
  hours.value = (period_secs ?? 3 * DAY) / 3600
  formError.value = ''
  editing.value = row
}
function addStep(): void {
  // A step after "for good" would never be reached.
  const before = form.value.durations.map((d) => (d === 0 ? 30 * DAY : d))
  form.value = { ...form.value, durations: [...before, before[before.length - 1]] }
}
function removeStep(): void {
  form.value = { ...form.value, durations: form.value.durations.slice(0, -1) }
}
async function save(): Promise<void> {
  if (!editing.value) return
  busy.value = true
  formError.value = ''
  try {
    const period_secs = form.value.threshold > 1 ? Math.round(hours.value * 3600) : null
    await saveCausePolicy(editing.value.cause, { ...form.value, period_secs })
    notice.value = `Saved. Iris follows it within seconds. Use Apply config so that KumoMTA does too: it reports failed attempts, ends waiting mail of suppressed recipients, and refuses mail for domains that do not exist.`
    editing.value = null
    await load()
  } catch (e: unknown) {
    formError.value = text(e)
  } finally {
    busy.value = false
  }
}
async function test(): Promise<void> {
  testError.value = ''
  try {
    result.value = await testBounceRules(answer.value)
  } catch (e: unknown) {
    result.value = null
    testError.value = text(e)
  }
}
onMounted(load)
</script>

<template>
  <section>
    <RouterLink v-if="chosen" to="/operations/suppression-causes">All suppression causes</RouterLink>
    <p v-if="chosen && causes && !visibleCauses.length" role="status">This suppression cause is unavailable.</p>
    <PageHeader
      title="Suppression Causes"
      description="Iris recognises why a delivery failed, and each cause has its own policy: whether, after how many failures and for how long the recipient is suppressed."
    />

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="notice" class="notice" role="status">{{ notice }}</p>
    <p v-if="!causes && !error" class="soft">Loading causes…</p>
    <div v-else-if="causes" class="scroll">
      <table>
        <caption class="soft">Numbers are of the last {{ days }} days.</caption>
        <thead>
          <tr>
            <th scope="col">Cause</th>
            <th scope="col">What happens</th>
            <th scope="col" class="num">Failures</th>
            <th scope="col" class="num">Suppressed</th>
            <th scope="col" class="num">Would be</th>
            <th v-if="writable" scope="col"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="c in visibleCauses" :key="c.cause" :class="{ hit: result?.cause === c.cause }">
            <th scope="row">{{ c.label }}</th>
            <td :class="{ soft: !c.policy || c.policy.mode === 'off' }">{{ effect(c) }}</td>
            <td class="num">{{ c.numbers.failures }}</td>
            <td class="num">{{ c.numbers.suppressed }}</td>
            <td class="num">{{ c.numbers.would }}</td>
            <td v-if="writable" class="actions">
              <button v-if="c.policy" type="button" class="btn-ghost" :aria-label="`Change ${c.label}`" @click="edit(c)">Change</button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
    <p class="soft">
      A delivery sets the count of an address back to zero. Causes that are the sender's fault or
      nobody's (spam or policy, a blocked IP, temporary problems) never suppress the recipient.
      An answer that Iris does not recognise can be given a cause with an own rule in
      <router-link to="/operations/bounce-rules">Bounce Rules</router-link>.
    </p>

    <div class="card">
      <h3>Try an answer</h3>
      <form class="try" @submit.prevent="test">
        <label>What the server answered <textarea v-model="answer" rows="2" required placeholder="452 4.2.2 Mailbox full" /></label>
        <button type="submit" :disabled="!answer.trim()">Test</button>
      </form>
      <p v-if="testError" class="error" role="alert">{{ testError }}</p>
      <p v-if="result" class="try-result" role="status">
        {{ result.summary }}
        <span v-if="result.assigned_by" class="soft sub">The own rule "{{ result.assigned_by.pattern }}" gave this cause.</span>
      </p>
    </div>

    <div class="card">
      <h3>Latest decisions</h3>
      <p v-if="!events.length" class="soft">Nothing was suppressed or watched yet.</p>
      <ul v-else class="events">
        <li v-for="(e, i) in events" :key="i">
          <time :datetime="e.at">{{ new Date(e.at).toLocaleString() }}</time>
          <span>
            {{ labelOf(e.cause) }}: {{ targetText(e.target) }}
            {{ e.suppressed ? 'was suppressed' : 'would have been suppressed' }}
            <span class="soft">({{ e.failures }} {{ e.failures === 1 ? 'failure' : 'failures' }}<template v-if="e.suppressed">, time {{ e.step }}</template>)</span>
          </span>
        </li>
      </ul>
    </div>

    <aside
      v-if="editing"
      v-focus-trap="{ onClose: () => (editing = null) }"
      class="drawer"
      role="dialog"
      aria-modal="true"
      aria-labelledby="cause-title"
    >
      <h3 id="cause-title">{{ editing.label }}</h3>
      <form @submit.prevent="save">
        <label>
          Mode
          <select v-model="form.mode" name="mode">
            <option v-for="(name, value) in MODES" :key="value" :value="value">{{ name }}</option>
          </select>
        </label>
        <label>
          After how many failures
          <input v-model.number="form.threshold" name="threshold" type="number" min="1" max="100" required />
        </label>
        <label v-if="form.threshold > 1">
          Within how many hours
          <input v-model.number="hours" name="period" type="number" min="0.02" max="720" step="any" required aria-describedby="period-help" />
        </label>
        <p v-if="form.threshold > 1" id="period-help" class="soft">Failed attempts count too, not only final bounces. 72 hours are 3 days.</p>
        <fieldset>
          <legend>For how long</legend>
          <label v-for="(_, i) in form.durations" :key="i">
            {{ form.durations.length === 1 ? 'Every time' : stepName(i) }}
            <select v-model.number="form.durations[i]" name="duration">
              <option v-for="d in choices(i)" :key="d.secs" :value="d.secs">{{ d.label }}</option>
            </select>
          </label>
          <div class="buttons">
            <button v-if="form.durations.length < MAX_STEPS" type="button" class="btn-ghost" @click="addStep">Add a step</button>
            <button v-if="form.durations.length > 1" type="button" class="btn-ghost" @click="removeStep">Remove the last step</button>
          </div>
          <p class="soft">With more steps, an address that fails again after its suppression ended is suppressed for longer. A year without a suppression starts again at the first step.</p>
        </fieldset>
        <p v-if="editing.cause === 'domain_missing'" class="soft">
          The whole domain is suppressed only when Iris's own name lookup finds no such domain. While
          on, mail for such a domain is also refused when it is submitted.
        </p>
        <p v-if="formError" class="error" role="alert">{{ formError }}</p>
        <div class="buttons">
          <button type="submit" :disabled="busy">Save</button>
          <button type="button" class="btn-ghost" @click="editing = null">Cancel</button>
        </div>
      </form>
    </aside>
  </section>
</template>

<style scoped>
.scroll {
  position: relative; /* keeps the hidden labels inside */
  overflow-x: auto;
  margin-bottom: 0.75rem;
}
table {
  width: 100%;
}
caption {
  caption-side: bottom;
  text-align: left;
  padding-top: 0.5rem;
}
tbody th {
  text-align: left;
  font-weight: 600;
  white-space: nowrap;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.actions {
  white-space: nowrap;
  text-align: right;
}
.hit {
  background: var(--color-surface-hover, rgba(115, 103, 240, 0.06));
}
.card {
  margin: 1.5rem 0;
}
.card h3 {
  margin-top: 0;
}
.events {
  list-style: none;
  padding: 0;
  margin: 0;
}
.events li {
  display: grid;
  grid-template-columns: minmax(9rem, max-content) 1fr;
  gap: 0.25rem 1rem;
  padding: 0.35rem 0;
  overflow-wrap: anywhere;
}
.events time {
  color: var(--color-text-muted, #64748b);
  font-variant-numeric: tabular-nums;
}
fieldset {
  margin: 0.75rem 0;
}
.sub {
  display: block;
}
.soft {
  color: var(--color-text-muted, #64748b);
  font-size: 0.85rem;
}
@media (max-width: 40rem) {
  .events li {
    grid-template-columns: 1fr;
  }
}
</style>
