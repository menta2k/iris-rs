<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, ref } from 'vue'
import PageHeader from '../../components/PageHeader.vue'
import {
  SEVERITY,
  createAlertRule,
  deleteAlertRule,
  fetchAlertKinds,
  fetchAlertRules,
  updateAlertRule,
  type AlertKind,
  type AlertParams,
  type AlertRule,
  type AlertRuleBody,
  type AlertRules,
} from '../../services/alerts'
import { ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'

const LASTING = [
  { label: 'At once', secs: 0 },
  { label: '1 minute', secs: 60 },
  { label: '5 minutes', secs: 300 },
  { label: '10 minutes', secs: 600 },
  { label: '15 minutes', secs: 900 },
  { label: '30 minutes', secs: 1800 },
  { label: '1 hour', secs: 3600 },
  { label: '1 day', secs: 86_400 },
]
const REPEAT = [
  { label: 'Never', secs: null },
  { label: 'Every hour', secs: 3600 },
  { label: 'Every 4 hours', secs: 14_400 },
  { label: 'Every day', secs: 86_400 },
  { label: 'Every week', secs: 604_800 },
]

const auth = useAuthStore()
const writable = computed(() => auth.can('alerts:write'))
const kinds = ref<AlertKind[]>([])
const rules = ref<AlertRules | null>(null)
const error = ref('')
const formError = ref('')
const busy = ref(false)
/** The rule in the drawer; '' for a new one. */
const editing = ref<string | null>(null)
const form = ref<AlertRuleBody>(empty())

function empty(): AlertRuleBody {
  return { name: '', kind: '', params: {}, severity: 'warning', for_secs: 300, repeat_secs: null, channels: [], enabled: true }
}
const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const kindOf = (kind: string): AlertKind | undefined => kinds.value.find((k) => k.kind === kind)
const chosen = computed(() => kindOf(form.value.kind))
const channels = computed(() => rules.value?.meta.channels ?? [])
/** Times set through the API need not be ones of ours. */
function withOwn<T extends number | null>(list: { label: string; secs: T }[], secs: T): { label: string; secs: T }[] {
  return list.some((l) => l.secs === secs) ? list : [...list, { label: `${secs} seconds`, secs }]
}
const label = (list: { label: string; secs: number | null }[], secs: number | null): string =>
  withOwn(list, secs).find((l) => l.secs === secs)?.label ?? ''

function condition(r: AlertRule): string {
  const kind = kindOf(r.kind)
  const p = r.params
  const title = kind?.title ?? r.kind
  return [
    title === r.name ? '' : title,
    p.limit === undefined ? '' : `over ${p.limit} ${kind?.limit?.label.toLowerCase() ?? ''}`,
    p.days === undefined ? '' : `${p.days} days before`,
    p.provider && `only ${p.provider}`,
    p.source && `only ${p.source}`,
    p.by && `per ${p.by === 'source' ? 'VMTA' : 'provider'}, from ${p.min_messages} messages`,
  ]
    .filter(Boolean)
    .join(', ')
}
function told(r: AlertRule): string {
  const names = r.channels.map((id) => channels.value.find((c) => c.id === id)).filter((c) => c !== undefined)
  return names.map((c) => (c.enabled ? c.name : `${c.name} (off)`)).join(', ') || 'Nobody'
}

async function load(): Promise<void> {
  try {
    const [k, r] = await Promise.all([kinds.value.length ? kinds.value : fetchAlertKinds(), fetchAlertRules()])
    kinds.value = k
    rules.value = r
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
async function change(what: () => Promise<unknown>): Promise<void> {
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
}
async function remove(r: AlertRule): Promise<void> {
  if (!(await ask(`Delete the rule "${r.name}"? Its open incidents end.`, 'Delete'))) return
  await change(() => deleteAlertRule(r.id))
}
function edit(r: AlertRule | null): void {
  const { name, kind, params, severity, for_secs, repeat_secs, enabled } = r ?? empty()
  const known = new Set(channels.value.map((c) => c.id))
  form.value = {
    name, kind, severity, for_secs, repeat_secs, enabled,
    params: { ...params },
    channels: (r?.channels ?? []).filter((c) => known.has(c)),
  }
  formError.value = ''
  editing.value = r?.id ?? ''
}
/** Each kind has its own settings. */
function choose(): void {
  const kind = chosen.value
  const params: AlertParams = {}
  if (kind?.limit) params.limit = kind.limit.default
  if (kind?.rate) Object.assign(params, { by: 'provider', min_messages: 100 })
  if (kind?.days) params.days = 14
  form.value = { ...form.value, params, name: form.value.name || (kind?.title ?? '') }
}
async function save(): Promise<void> {
  busy.value = true
  formError.value = ''
  const { provider, source, ...others } = form.value.params
  const params: AlertParams = { ...others, ...(provider?.trim() && { provider }), ...(source?.trim() && { source }) }
  try {
    if (editing.value) await updateAlertRule(editing.value, { ...form.value, params })
    else await createAlertRule({ ...form.value, params })
    editing.value = null
    await load()
  } catch (e: unknown) {
    formError.value = text(e)
  } finally {
    busy.value = false
  }
}
onMounted(load)
</script>

<template>
  <section>
    <PageHeader title="Alert Rules" description="What Iris watches, and who hears about it.">
      <template #actions>
        <button v-if="writable" type="button" :disabled="!rules" @click="edit(null)">Add rule</button>
      </template>
    </PageHeader>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!rules && !error" class="soft">Loading rules…</p>
    <template v-if="rules">
      <p v-if="!channels.length" class="notice">
        There is no channel yet. <RouterLink to="/operations/notifications">Add one under Notifications</RouterLink>, then choose it in the rules.
      </p>
      <p v-if="!rules.data.length" class="soft">There are no rules, so Iris notices nothing.</p>
      <div v-else class="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">Rule</th>
              <th scope="col">Severity</th>
              <th scope="col">Must last</th>
              <th scope="col">Who is told</th>
              <th scope="col">State</th>
              <th v-if="writable" scope="col"><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="r in rules.data" :key="r.id">
              <td class="name">{{ r.name }}<span class="soft sub">{{ condition(r) }}</span></td>
              <td><span class="severity" :class="r.severity"><span aria-hidden="true">{{ SEVERITY[r.severity].mark }}</span> {{ SEVERITY[r.severity].label }}</span></td>
              <td class="time">{{ label(LASTING, r.for_secs) }}</td>
              <td>{{ told(r) }}<span v-if="r.repeat_secs" class="soft sub">Reminder: {{ label(REPEAT, r.repeat_secs).toLowerCase() }}</span></td>
              <td>{{ r.enabled ? 'On' : 'Off' }}</td>
              <td v-if="writable" class="actions">
                <button type="button" class="btn-ghost" :disabled="busy" @click="change(() => updateAlertRule(r.id, { enabled: !r.enabled }))">{{ r.enabled ? 'Turn off' : 'Turn on' }}</button>
                <button type="button" class="btn-ghost" @click="edit(r)">Edit</button>
                <button type="button" class="btn-ghost" :disabled="busy" @click="remove(r)">Delete</button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <aside v-if="editing !== null" v-focus-trap="{ onClose: () => (editing = null) }" class="drawer" role="dialog" aria-modal="true" aria-labelledby="alert-rule-title">
      <h3 id="alert-rule-title">{{ editing ? 'Edit rule' : 'Add rule' }}</h3>
      <form @submit.prevent="save">
        <label>
          Watch
          <select v-model="form.kind" required :disabled="editing !== ''" @change="choose">
            <option value="" disabled>Choose…</option>
            <option v-for="k in kinds" :key="k.kind" :value="k.kind">{{ k.title }}</option>
          </select>
        </label>
        <p v-if="chosen" class="soft">{{ chosen.description }}</p>
        <label>Name <input v-model="form.name" type="text" required maxlength="100" /></label>
        <label v-if="chosen?.limit">
          {{ chosen.limit.label }} over
          <input v-model.number="form.params.limit" type="number" step="any" :min="chosen.limit.min" :max="chosen.limit.max" required />
        </label>
        <label v-if="chosen?.days">Days before <input v-model.number="form.params.days" type="number" min="1" max="365" required /></label>
        <template v-if="chosen?.rate">
          <label>
            For each
            <select v-model="form.params.by">
              <option value="provider">Mailbox provider</option>
              <option value="source">VMTA</option>
            </select>
          </label>
          <label>Only the provider <input v-model="form.params.provider" type="text" maxlength="255" placeholder="All, or for example google" /></label>
          <label>Only the VMTA <input v-model="form.params.source" type="text" maxlength="255" placeholder="All" /></label>
          <label>From how many messages <input v-model.number="form.params.min_messages" type="number" min="1" required /></label>
        </template>
        <label>
          Severity
          <select v-model="form.severity">
            <option v-for="(s, key) in SEVERITY" :key="key" :value="key">{{ s.label }}</option>
          </select>
        </label>
        <label>
          Must last
          <select v-model="form.for_secs">
            <option v-for="l in withOwn(LASTING, form.for_secs)" :key="l.secs" :value="l.secs">{{ l.label }}</option>
          </select>
        </label>
        <fieldset>
          <legend>Who is told</legend>
          <p v-if="!channels.length" class="soft">There is no channel yet.</p>
          <label v-for="c in channels" :key="c.id" class="check">
            <input v-model="form.channels" type="checkbox" :value="c.id" /> {{ c.name }}{{ c.enabled ? '' : ' (off)' }}
          </label>
        </fieldset>
        <label>
          Remind while nobody has acknowledged
          <select v-model="form.repeat_secs">
            <option v-for="l in withOwn(REPEAT, form.repeat_secs)" :key="String(l.secs)" :value="l.secs">{{ l.label }}</option>
          </select>
        </label>
        <label class="check"><input v-model="form.enabled" type="checkbox" /> On</label>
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
.scroll { position: relative; overflow-x: auto; }
table { width: 100%; }
.name { min-width: 14rem; overflow-wrap: anywhere; }
.sub { display: block; font-size: 0.85rem; }
.time { white-space: nowrap; }
.actions { white-space: nowrap; text-align: right; }
.actions button + button { margin-left: 0.4rem; }
.severity { font-weight: 600; white-space: nowrap; }
.severity.critical, .error { color: var(--color-danger); }
.severity.warning { color: var(--color-warn); }
.severity.info { color: var(--color-info); }
.soft { color: var(--color-ink-soft); }
.notice { padding: 0.7rem 0.9rem; border: 1px solid var(--color-warn); border-radius: 0.4rem; }
fieldset { border: 1px solid var(--color-line); border-radius: 0.4rem; margin: 0 0 1rem; }
.check { display: flex; gap: 0.5rem; align-items: center; }
.check input { width: auto; }
</style>
