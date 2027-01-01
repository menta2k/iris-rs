<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useViewQuery } from '../../composables/useViewQuery'
import PageHeader from '../../components/PageHeader.vue'
import Pager from '../../components/Pager.vue'
import SilenceForm from '../../components/SilenceForm.vue'
import {
  SEVERITY,
  endSilence,
  fetchAlertRules,
  fetchIncidents,
  fetchSilences,
  lasted,
  type AlertRules,
  type Incident,
  type IncidentState,
  type Severity,
  type Silence,
} from '../../services/alerts'
import { ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'

const EVERY_MS = 30_000
const PER_PAGE = 50

const auth = useAuthStore()
const writable = computed(() => auth.can('alerts:write'))
const incidents = ref<Incident[] | null>(null)
const total = ref(0)
const view = useViewQuery()
const page = ref(view.page())
const states: IncidentState[] = ['pending', 'open', 'resolved']
const initialState = view.get('state') as IncidentState
const initialSeverity = view.get('severity') as Severity
const state = ref<IncidentState | ''>(states.includes(initialState) ? initialState : '')
const severity = ref<Severity | ''>(Object.hasOwn(SEVERITY, initialSeverity) ? initialSeverity : '')
const rules = ref<AlertRules | null>(null)
const silences = ref<Silence[]>([])
const silencing = ref(false)
const error = ref('')
let latest = 0
let timer: ReturnType<typeof setInterval> | undefined

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const when = (at: string): string => new Date(at).toLocaleString()
const ruleName = (id: string | null): string => rules.value?.data.find((r) => r.id === id)?.name ?? 'All rules'
/** Why nobody hears about incidents; empty if somebody does. */
const deaf = computed(() => {
  const r = rules.value
  if (!r) return ''
  const on = new Set(r.meta.channels.filter((c) => c.enabled).map((c) => c.id))
  if (!r.data.some((rule) => rule.enabled && rule.channels.some((c) => on.has(c)))) {
    return 'No rule has a channel that is on, so nobody is notified.'
  }
  if (r.meta.notifications.mode === 'live') return ''
  return r.meta.notifications.mode === 'simulated' ? 'Notifications are only simulated.' : 'Notifications are turned off.'
})
function condition(i: Incident): string {
  if (i.state === 'pending') return 'Not lasting long enough yet'
  if (i.state === 'resolved') return `Over after ${lasted(i.started_at, i.resolved_at)}`
  const more = [i.acknowledged_by && `acknowledged by ${i.acknowledged_by}`, i.silenced && 'silenced'].filter(Boolean)
  return ['Open', ...more].join(', ')
}

async function load(): Promise<void> {
  const mine = ++latest
  try {
    const [list, r, s] = await Promise.all([
      fetchIncidents(state.value, severity.value, page.value),
      fetchAlertRules(),
      fetchSilences(),
    ])
    if (mine !== latest) return
    incidents.value = list.data
    total.value = list.meta.total
    rules.value = r
    silences.value = s
    error.value = ''
  } catch (e: unknown) {
    if (mine === latest) error.value = text(e)
  }
}
async function end(silence: Silence): Promise<void> {
  try {
    await endSilence(silence.id)
    await load()
  } catch (e: unknown) {
    error.value = text(e)
  }
}
function silenced(): void {
  silencing.value = false
  void load()
}
watch([state, severity], () => {
  if (page.value === 1) void load()
  else page.value = 1
})
watch(page, load)
watch([page, state, severity], () => view.save({
  page: page.value > 1 ? page.value : undefined, state: state.value, severity: severity.value,
}))
onMounted(() => {
  void load()
  timer = setInterval(load, EVERY_MS)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <section>
    <PageHeader title="Alerts" description="Problems that Iris has noticed. Each has one incident, from its start to its end.">
      <template #actions>
        <button v-if="writable" type="button" class="btn-ghost" @click="silencing = true">Silence…</button>
        <RouterLink to="/operations/alert-rules" class="rules">Rules</RouterLink>
      </template>
    </PageHeader>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="deaf" class="notice">{{ deaf }} <RouterLink to="/operations/alert-rules">Choose channels in the rules</RouterLink>.</p>

    <div class="filters">
      <label>
        State
        <select v-model="state">
          <option value="">Open and over</option>
          <option value="open">Open</option>
          <option value="resolved">Over</option>
          <option value="pending">Not lasting long enough yet</option>
        </select>
      </label>
      <label>
        Severity
        <select v-model="severity">
          <option value="">All</option>
          <option v-for="(s, key) in SEVERITY" :key="key" :value="key">{{ s.label }}</option>
        </select>
      </label>
    </div>

    <p v-if="!incidents && !error" class="soft">Loading incidents…</p>
    <p v-else-if="incidents && !incidents.length" class="soft">
      {{ state || severity ? 'No incident matches.' : 'Nothing has happened so far.' }}
    </p>
    <div v-else-if="incidents" class="scroll">
      <table class="mobile-records">
        <thead>
          <tr>
            <th scope="col">Severity</th>
            <th scope="col">Problem</th>
            <th scope="col">Since</th>
            <th scope="col">State</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="i in incidents" :key="i.id" :class="{ over: i.state === 'resolved' }">
            <td data-label="Severity"><span class="severity" :class="i.severity"><span aria-hidden="true">{{ SEVERITY[i.severity].mark }}</span> {{ SEVERITY[i.severity].label }}</span></td>
            <td data-label="Problem" class="problem">
              <RouterLink :to="`/operations/alerts/${i.id}`" :data-return-focus="'incident-' + i.id">{{ i.rule }}: {{ i.subject }}</RouterLink>
              <span class="soft sub">{{ i.summary }}</span>
            </td>
            <td data-label="Since"><time :datetime="i.started_at">{{ when(i.started_at) }}</time></td>
            <td data-label="State">{{ condition(i) }}</td>
          </tr>
        </tbody>
      </table>
    </div>
    <Pager v-if="total > PER_PAGE" v-model:page="page" :page-size="PER_PAGE" :page-size-options="[PER_PAGE]" :total="total" />

    <div v-if="silences.length" class="card">
      <h3 id="silences">Silences</h3>
      <ul>
        <li v-for="s in silences" :key="s.id">
          <div>
            <strong>{{ ruleName(s.rule_id) }}{{ s.subject ? `: ${s.subject}` : '' }}</strong> until {{ when(s.until) }}
            <span class="soft sub">{{ s.reason }} ({{ s.created_by }})</span>
          </div>
          <button v-if="writable" type="button" class="btn-ghost" :aria-label="`End the silence of ${s.subject ?? ruleName(s.rule_id)}`" @click="end(s)">End now</button>
        </li>
      </ul>
    </div>
    <SilenceForm v-if="silencing" :rules="rules?.data ?? []" @close="silencing = false" @saved="silenced" />
  </section>
</template>

<style scoped>
.filters { display: flex; flex-wrap: wrap; gap: 1rem; margin-bottom: 1rem; }
.rules { align-self: center; margin-left: 0.5rem; }
.notice { padding: 0.7rem 0.9rem; border: 1px solid var(--color-warn); border-radius: 0.4rem; }
.scroll { position: relative; overflow-x: auto; margin-bottom: 1rem; }
table { width: 100%; }
.problem { min-width: 14rem; overflow-wrap: anywhere; }
.sub { display: block; }
.over { opacity: 0.75; }
.severity { font-weight: 600; white-space: nowrap; }
.severity.critical, .error { color: var(--color-danger); }
.severity.warning { color: var(--color-warn); }
.severity.info { color: var(--color-info); }
.soft { color: var(--color-ink-soft); }
.card { margin-top: 1.5rem; }
.card h3 { margin-top: 0; }
.card ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 0.8rem; }
.card li { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 0.8rem; overflow-wrap: anywhere; }
</style>
