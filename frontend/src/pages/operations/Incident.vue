<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useUnsavedChanges } from '../../composables/useUnsavedChanges'
import { useRoute } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import SilenceForm from '../../components/SilenceForm.vue'
import {
  SEVERITY,
  acknowledgeIncident,
  addIncidentNote,
  fetchAlertRules,
  fetchIncident,
  lasted,
  type AlertRule,
  type IncidentDetail,
} from '../../services/alerts'
import { ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'

const EVERY_MS = 30_000
const EVENTS: Record<string, string> = {
  opened: 'Opened',
  notified: 'Notified',
  failed: 'Not notified',
  acknowledged: 'Acknowledged',
  note: 'Note',
  silenced: 'Silence',
  resolved: 'Over',
  config_version: 'Configuration',
  deployment: 'Deployment',
  maintenance: 'Maintenance',
}

interface Entry {
  at: string
  kind: string
  text: string
  actor?: string | null
  version?: number
  /** Changed around the incident, not a part of it. */
  outside: boolean
}

const route = useRoute()
const auth = useAuthStore()
const writable = computed(() => auth.can('alerts:write'))
const incident = ref<IncidentDetail | null>(null)
const rules = ref<AlertRule[]>([])
const error = ref('')
const busy = ref(false)
const note = ref('')
useUnsavedChanges(() => !!note.value.trim() && !busy.value)
const silencing = ref(false)
let timer: ReturnType<typeof setInterval> | undefined

const id = computed(() => String(route.params.id))
const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const when = (at: string): string => new Date(at).toLocaleString()
const line = computed<Entry[]>(() => {
  const i = incident.value
  if (!i) return []
  const began: Entry = { at: i.started_at, kind: 'Began', text: 'The problem was noticed.', outside: false }
  return [
    ...i.context.map((c) => ({ ...c, outside: true })),
    began,
    ...i.events.map((e) => ({ ...e, outside: false })),
  ].sort((a, b) => new Date(a.at).getTime() - new Date(b.at).getTime())
})

async function load(): Promise<void> {
  const wanted = id.value
  try {
    const found = await fetchIncident(wanted)
    if (wanted !== id.value) return
    incident.value = found
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
async function change(what: () => Promise<unknown>): Promise<boolean> {
  busy.value = true
  let failed = ''
  try {
    await what()
  } catch (e: unknown) {
    failed = text(e)
  }
  await load()
  if (failed) error.value = failed
  busy.value = false
  return !failed
}
async function addNote(): Promise<void> {
  const i = incident.value
  if (i && (await change(() => addIncidentNote(i.id, note.value)))) note.value = ''
}
async function openSilence(): Promise<void> {
  try {
    rules.value = (await fetchAlertRules()).data
    silencing.value = true
  } catch (e: unknown) {
    error.value = text(e)
  }
}
function silenced(): void {
  silencing.value = false
  void load()
}
watch(id, () => {
  incident.value = null
  void load()
})
onMounted(() => {
  void load()
  timer = setInterval(load, EVERY_MS)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <section>
    <p><RouterLink to="/operations/alerts">All alerts</RouterLink></p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!incident && !error" class="soft">Loading incident…</p>
    <template v-if="incident">
      <PageHeader :title="`${incident.rule}: ${incident.subject}`" :description="incident.summary">
        <template #actions>
          <button v-if="writable && incident.state === 'open' && !incident.acknowledged_by" type="button" :disabled="busy" @click="change(() => acknowledgeIncident(incident!.id))">Acknowledge</button>
          <button v-if="writable && incident.state === 'open'" type="button" class="btn-ghost" @click="openSilence">Silence…</button>
        </template>
      </PageHeader>
      <dl class="card">
        <div><dt>Severity</dt><dd><span class="severity" :class="incident.severity"><span aria-hidden="true">{{ SEVERITY[incident.severity].mark }}</span> {{ SEVERITY[incident.severity].label }}</span></dd></div>
        <div><dt>State</dt><dd>{{ { pending: 'Not lasting long enough yet', open: 'Open', resolved: 'Over' }[incident.state] }}{{ incident.silenced && incident.state === 'open' ? ', silenced' : '' }}</dd></div>
        <div><dt>Began</dt><dd>{{ when(incident.started_at) }}</dd></div>
        <div><dt>{{ incident.resolved_at ? 'Lasted' : 'Lasts for' }}</dt><dd>{{ lasted(incident.started_at, incident.resolved_at) }}</dd></div>
        <div v-if="incident.acknowledged_by && incident.acknowledged_at"><dt>Acknowledged</dt><dd>{{ incident.acknowledged_by }}, {{ when(incident.acknowledged_at) }}</dd></div>
      </dl>

      <h3>What happened</h3>
      <p class="soft">With configuration changes, deployments and maintenance from 24 hours before.</p>
      <ol>
        <li v-for="(e, index) in line" :key="index" :class="{ outside: e.outside, began: e.kind === 'Began' }">
          <time :datetime="e.at">{{ when(e.at) }}</time>
          <div>
            <strong>{{ EVENTS[e.kind] ?? e.kind }}</strong>
            <span class="text">{{ e.text }}</span>
            <span v-if="e.actor" class="soft"> {{ e.actor }}</span>
            <RouterLink v-if="e.kind === 'config_version' && (e.version ?? 0) > 1 && auth.can('vmta:read')" :to="`/operations/config-history?version=${e.version}`" :data-return-focus="'version-' + e.version + '-' + index">See its changes</RouterLink>
          </div>
        </li>
      </ol>
      <form v-if="writable" class="card" @submit.prevent="addNote">
        <label>Note <textarea v-model="note" rows="2" required maxlength="1000" /></label>
        <button type="submit" :disabled="busy || !note.trim()">Add note</button>
      </form>
      <SilenceForm v-if="silencing" :rules="rules" :rule-id="incident.rule_id" :subject="incident.subject" @close="silencing = false" @saved="silenced" />
    </template>
  </section>
</template>

<style scoped>
section { overflow-wrap: anywhere; }
section > p:first-child { margin-bottom: 0.6rem; }
form { display: grid; gap: 0.7rem; justify-items: start; }
form label { width: 100%; }
dl { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 11rem), 1fr)); gap: 1rem; margin: 0 0 1.5rem; }
dt { color: var(--color-ink-soft); font-size: 0.85rem; }
dd { margin: 0; }
.severity { font-weight: 600; }
.severity.critical, .error { color: var(--color-danger); }
.severity.warning { color: var(--color-warn); }
.severity.info { color: var(--color-info); }
.soft, time { color: var(--color-ink-soft); }
ol { list-style: none; margin: 0 0 1.5rem; padding: 0; }
li { display: grid; grid-template-columns: 13.5rem minmax(0, 1fr); gap: 0.2rem 1rem; padding: 0.6rem 0 0.6rem 0.9rem; border-left: 3px solid var(--color-line); }
li.began { border-left-color: var(--color-danger); }
li.outside { border-left-style: dashed; }
.text { margin: 0 0.4rem; white-space: pre-line; }
@media (max-width: 640px) {
  li { grid-template-columns: minmax(0, 1fr); }
}
</style>
