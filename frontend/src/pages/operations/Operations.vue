<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'
import PageHeader from '../../components/PageHeader.vue'

interface GlobalSettings {
  bounce_domain: string
  suppression_ttl_secs: number
  auto_suppress_hard_bounces: boolean
  soft_bounce_threshold: number
  fbl_require_verification: boolean
}
/** When a saved setting is followed: by itself, or only after Apply config. */
type Applies = 'live' | 'apply'
interface SettingsReply {
  data: GlobalSettings
  applies: Record<keyof GlobalSettings, Applies>
}
interface Monitor {
  enabled: boolean
  notify_email: string
}
interface QueueInfo {
  name: string
  messages: number
  status: string
}
/** A live queue plus its name parsed into route-identifying parts. */
interface QueueRow extends QueueInfo {
  tenant: string
  domain: string
  campaign: string
  routing: string
}

const auth = useAuthStore()
const queues = ref<QueueRow[]>([])
const queuesTotal = ref(0)
const queuesLoading = ref(false)
const queuesError = ref('')
const queuesLoaded = ref(false)

/**
 * Split a kumod scheduled-queue name — `campaign:tenant@domain!routing_domain`
 * and its shorter variants — into its parts so the table can show the route
 * (tenant) and destination separately. Missing parts come back empty.
 */
function parseQueue(name: string): Pick<QueueRow, 'tenant' | 'domain' | 'campaign' | 'routing'> {
  let campaign = ''
  let tenant = ''
  let domain = ''
  let routing = ''
  const at = name.indexOf('@')
  if (at === -1) {
    domain = name
  } else {
    const left = name.slice(0, at)
    const right = name.slice(at + 1)
    const colon = left.indexOf(':')
    if (colon === -1) {
      tenant = left
    } else {
      campaign = left.slice(0, colon)
      tenant = left.slice(colon + 1)
    }
    const bang = right.indexOf('!')
    if (bang === -1) {
      domain = right
    } else {
      domain = right.slice(0, bang)
      routing = right.slice(bang + 1)
    }
  }
  return { tenant, domain, campaign, routing }
}

async function loadQueues(): Promise<void> {
  if (!auth.can('queue:read')) return
  queuesLoading.value = true
  queuesError.value = ''
  try {
    const reply = await apiFetch<{ data: QueueInfo[] }>('/queues')
    queues.value = reply.data.map((q) => ({ ...q, ...parseQueue(q.name) }))
    queuesTotal.value = reply.data.reduce((sum, q) => sum + q.messages, 0)
    queuesLoaded.value = true
  } catch (e: unknown) {
    queuesError.value = msg(e)
    queues.value = []
    queuesTotal.value = 0
  } finally {
    queuesLoading.value = false
  }
}

/** Target the suspend/resume/bounce controls at a clicked queue row. */
function selectQueue(name: string): void {
  queueName.value = name
}

const settings = reactive<GlobalSettings>({
  bounce_domain: '',
  suppression_ttl_secs: 2592000,
  auto_suppress_hard_bounces: true,
  soft_bounce_threshold: 5,
  fbl_require_verification: true,
})
const applies = ref<Partial<Record<keyof GlobalSettings, Applies>>>({})
/** The bounce domain as stored, to tell whether saving changed it. */
const savedBounceDomain = ref('')
const monitor = reactive<Monitor>({ enabled: false, notify_email: '' })
const queueName = ref('default')
const diagnoseSender = ref('')
const rblIp = ref('')
const message = ref('')
const error = ref('')

function msg(e: unknown): string {
  return e instanceof ApiError ? e.message : 'Request failed'
}
async function run(fn: () => Promise<string>): Promise<void> {
  error.value = ''
  message.value = ''
  try {
    message.value = await fn()
  } catch (e: unknown) {
    error.value = msg(e)
  }
}

onMounted(async () => {
  try {
    assignSettings(await apiFetch<SettingsReply>('/global-settings'))
    const m = (await apiFetch<{ data: Monitor }>('/system-monitor')).data
    monitor.enabled = m.enabled
    monitor.notify_email = m.notify_email
  } catch (e: unknown) {
    error.value = msg(e)
  }
  await loadQueues()
})
function assignSettings(reply: SettingsReply): void {
  Object.assign(settings, reply.data)
  applies.value = reply.applies
  savedBounceDomain.value = reply.data.bounce_domain
}
function appliesText(name: keyof GlobalSettings): string {
  const when = applies.value[name]
  if (!when) return ''
  return when === 'apply' ? 'Takes effect after Apply config.' : 'Takes effect within 10 seconds.'
}

function saveSettings(): Promise<void> {
  return run(async () => {
    const before = savedBounceDomain.value
    assignSettings(
      await apiFetch<SettingsReply>('/global-settings', { method: 'PUT', body: { ...settings } }),
    )
    return savedBounceDomain.value === before
      ? 'Global settings saved'
      : 'Global settings saved. Use Apply config to start using the new bounce domain. Later bounces to the previous one are then refused, unless the configuration file names it.'
  })
}
function saveMonitor(): Promise<void> {
  return run(async () => {
    await apiFetch('/system-monitor', { method: 'PUT', body: { ...monitor } })
    return 'System monitor saved'
  })
}
function testMonitor(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: { summary: string } }>('/system-monitor/test', { method: 'POST' })
    return r.data.summary
  })
}
function queueAction(action: string): Promise<void> {
  // Bounce discards every queued message for the target — confirm first.
  if (
    action === 'bounce' &&
    !window.confirm(
      `Bounce queue "${queueName.value}"? This permanently discards its queued messages.`,
    )
  ) {
    return Promise.resolve()
  }
  return run(async () => {
    const r = await apiFetch<{ data: { summary: string } }>('/queues/action', {
      method: 'POST',
      body: { action, queue: queueName.value },
    })
    await loadQueues()
    return r.data.summary
  })
}
function diagnose(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: unknown }>('/tools/diagnose', { method: 'POST', body: { sender: diagnoseSender.value } })
    return JSON.stringify(r.data)
  })
}
function rblCheck(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: unknown }>('/tools/rbl-check', { method: 'POST', body: { ip: rblIp.value } })
    return JSON.stringify(r.data)
  })
}
</script>

<template>
  <section>
    <PageHeader
      title="Operations"
      description="Global policy settings, system-monitor alerts, queue control and sender diagnostics."
    />

    <p v-if="message" class="banner banner-ok" role="status"><span>✓</span><span>{{ message }}</span></p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <div class="ops">
      <fieldset>
        <legend>Global Settings</legend>
        <div data-setting="bounce_domain">
          <label>Bounce domain <input v-model="settings.bounce_domain" type="text" /></label>
          <p class="hint">
            Used in signed return addresses (VERP), if those are enabled. All mail to this domain is treated as bounces, so use one for nothing else. Empty keeps the domain from
            the configuration file. {{ appliesText('bounce_domain') }}
          </p>
        </div>
        <div data-setting="suppression_ttl_secs">
          <label>
            Suppression duration (seconds)
            <input v-model.number="settings.suppression_ttl_secs" type="number" min="0" max="315360000" />
          </label>
          <p class="hint">
            For new automatic suppressions; 0 never expires. {{ appliesText('suppression_ttl_secs') }}
          </p>
        </div>
        <div data-setting="soft_bounce_threshold">
          <label>
            Soft-bounce threshold
            <input v-model.number="settings.soft_bounce_threshold" type="number" min="0" max="1000" />
          </label>
          <p class="hint">
            Suppress after this many messages failed for an unclear reason, such as a full mailbox,
            with no delivery in between; 0 turns this off. {{ appliesText('soft_bounce_threshold') }}
          </p>
        </div>
        <div data-setting="auto_suppress_hard_bounces">
          <label class="check"><input v-model="settings.auto_suppress_hard_bounces" type="checkbox" /> Auto-suppress hard bounces</label>
          <p class="hint">
            When the recipient does not exist or is disabled. {{ appliesText('auto_suppress_hard_bounces') }}
          </p>
        </div>
        <div data-setting="fbl_require_verification">
          <label class="check"><input v-model="settings.fbl_require_verification" type="checkbox" /> FBL requires verification</label>
          <p class="hint">
            Complaints suppress only if they come from a verified feedback loop.
            {{ appliesText('fbl_require_verification') }}
          </p>
        </div>
        <div class="row"><button type="button" @click="saveSettings">Save settings</button></div>
      </fieldset>

      <fieldset>
        <legend>System Monitor</legend>
        <label class="check"><input v-model="monitor.enabled" type="checkbox" /> Enabled</label>
        <label>Notify email <input v-model="monitor.notify_email" type="email" /></label>
        <div class="row">
          <button type="button" @click="saveMonitor">Save</button>
          <button type="button" class="btn-ghost" @click="testMonitor">Send test</button>
        </div>
      </fieldset>

      <fieldset v-if="auth.can('queue:read')" class="span">
        <legend>Live Queues</legend>
        <div class="q-head">
          <p class="q-summary">
            <strong>{{ queuesTotal.toLocaleString() }}</strong> message(s) across
            <strong>{{ queues.length }}</strong> queue(s)
          </p>
          <button type="button" class="btn-ghost" :disabled="queuesLoading" @click="loadQueues">
            {{ queuesLoading ? 'Refreshing…' : 'Refresh' }}
          </button>
        </div>
        <p v-if="queuesError" class="error" role="alert">
          Could not reach the MTA to list queues: {{ queuesError }}
        </p>
        <p v-else-if="queuesLoaded && queues.length === 0" class="q-empty">
          No scheduled queues — nothing is waiting to send.
        </p>
        <table v-else-if="queues.length" class="q-table">
          <thead>
            <tr>
              <th scope="col">Route (tenant)</th>
              <th scope="col">Destination</th>
              <th scope="col" class="num">Waiting</th>
              <th scope="col">Status</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="q in queues"
              :key="q.name"
              :class="{ active: q.name === queueName }"
              tabindex="0"
              @click="selectQueue(q.name)"
              @keydown.enter="selectQueue(q.name)"
            >
              <td>
                <span class="q-tenant">{{ q.tenant || '—' }}</span>
                <span v-if="q.campaign" class="q-sub">campaign: {{ q.campaign }}</span>
              </td>
              <td>
                <span>{{ q.domain || '—' }}</span>
                <span v-if="q.routing" class="q-sub">via {{ q.routing }}</span>
              </td>
              <td class="num">{{ q.messages.toLocaleString() }}</td>
              <td><span class="q-status" :class="`st-${q.status}`">{{ q.status }}</span></td>
            </tr>
          </tbody>
        </table>
        <p class="q-hint">Click a queue to target it with the controls below.</p>
      </fieldset>

      <fieldset>
        <legend>Queue Control</legend>
        <label>Queue <input v-model="queueName" type="text" /></label>
        <div class="row">
          <button type="button" @click="queueAction('suspend')">Suspend</button>
          <button type="button" class="btn-ghost" @click="queueAction('resume')">Resume</button>
          <button type="button" class="btn-danger" @click="queueAction('bounce')">Bounce</button>
        </div>
      </fieldset>

      <fieldset>
        <legend>Tools</legend>
        <label>Diagnose sender <input v-model="diagnoseSender" type="text" /></label>
        <div class="row"><button type="button" @click="diagnose">Diagnose</button></div>
        <label>RBL check IP <input v-model="rblIp" type="text" /></label>
        <div class="row"><button type="button" @click="rblCheck">Check</button></div>
      </fieldset>
    </div>
  </section>
</template>

<style scoped>
.ops {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(20rem, 1fr));
  gap: 1.25rem;
  align-items: start;
}
.check {
  display: flex !important;
  align-items: center;
  gap: 0.5rem;
}
.hint {
  margin: 0.2rem 0 0.75rem;
  font-size: 0.8rem;
  color: var(--color-text-muted, #64748b);
}
.row {
  display: flex;
  gap: 0.5rem;
  margin-top: 0.25rem;
}
.banner {
  margin-bottom: 1rem;
}
.span {
  grid-column: 1 / -1;
}
.q-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  margin-bottom: 0.5rem;
}
.q-summary {
  margin: 0;
  color: var(--color-text-muted, #64748b);
}
.q-empty {
  margin: 0.5rem 0;
  color: var(--color-text-muted, #64748b);
}
.q-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 0.9rem;
}
.q-table th,
.q-table td {
  text-align: left;
  padding: 0.5rem 0.75rem;
  border-bottom: 1px solid var(--color-border, #e2e8f0);
}
.q-table th {
  font-weight: 600;
  color: var(--color-text-muted, #64748b);
}
.q-table .num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.q-table tbody tr {
  cursor: pointer;
}
.q-table tbody tr:hover {
  background: var(--color-surface-hover, rgba(115, 103, 240, 0.06));
}
.q-table tbody tr.active {
  background: var(--brand-50, rgba(115, 103, 240, 0.12));
}
.q-tenant {
  font-weight: 600;
}
.q-sub {
  display: block;
  font-size: 0.78rem;
  color: var(--color-text-muted, #94a3b8);
}
.q-status {
  display: inline-block;
  padding: 0.1rem 0.5rem;
  border-radius: 999px;
  font-size: 0.78rem;
  text-transform: capitalize;
}
.st-active {
  background: rgba(40, 199, 111, 0.16);
  color: var(--color-success, #28c76f);
}
.st-suspended {
  background: rgba(234, 84, 85, 0.16);
  color: var(--color-danger, #ea5455);
}
.q-hint {
  margin: 0.6rem 0 0;
  font-size: 0.8rem;
  color: var(--color-text-muted, #94a3b8);
}
</style>
