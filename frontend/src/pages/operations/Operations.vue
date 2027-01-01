<script setup lang="ts">
import { useUnsavedChanges } from '../../composables/useUnsavedChanges'
import { computed, onMounted, reactive, ref } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'
import SystemMonitor from '../../components/SystemMonitor.vue'
import BlocklistCheck from '../../components/BlocklistCheck.vue'
import MessageEventsCost from '../../components/MessageEventsCost.vue'
import ReturnAddressRecords from '../../components/ReturnAddressRecords.vue'
import PageHeader from '../../components/PageHeader.vue'

interface GlobalSettings {
  bounce_domain: string
  signed_return_addresses: boolean
  suppression_ttl_secs: number
  auto_suppress_hard_bounces: boolean
  soft_bounce_threshold: number
  fbl_require_verification: boolean
  record_message_events: boolean
  cluster_throttles: boolean
  add_message_id: boolean
  record_message_facts: boolean
  /** Seconds for which mail is retried; null: as long as KumoMTA does by itself. */
  max_retry_secs: number | null
  /** DNS servers the checks ask; empty: the resolver of the node. */
  check_dns_servers: string[]
}
/** When a saved setting is followed: by itself, or only after Apply config. */
type Applies = 'live' | 'apply'
interface SettingsReply {
  data: GlobalSettings
  applies: Record<keyof GlobalSettings, Applies>
  /** Whether there are nodes to share limits with, and whether the file of this node does it. */
  shared_limits: { clustered: boolean; from_file: boolean }
}
const auth = useAuthStore()

const settings = reactive<GlobalSettings>({
  bounce_domain: '',
  signed_return_addresses: false,
  suppression_ttl_secs: 2592000,
  auto_suppress_hard_bounces: true,
  soft_bounce_threshold: 5,
  fbl_require_verification: true,
  record_message_events: false,
  cluster_throttles: false,
  add_message_id: false,
  record_message_facts: false,
  max_retry_secs: null,
  check_dns_servers: [],
})
/** The DNS servers as one line, separated by commas or spaces. */
const dnsServers = computed<string>({
  get: () => settings.check_dns_servers.join(', '),
  set: (value) => {
    settings.check_dns_servers = value.split(/[\s,]+/).filter(Boolean)
  },
})
const unit = ref(1)
const duration = computed({
  get:()=>settings.suppression_ttl_secs / unit.value,
  set:(value:number)=>{settings.suppression_ttl_secs=Math.round(value*unit.value)},
})
const retryUnit = ref(86400)
/** The retry time in its unit; empty: KumoMTA's own time. */
const retry = computed<number | ''>({
  get: () => (settings.max_retry_secs === null ? '' : settings.max_retry_secs / retryUnit.value),
  set: (value) => {
    settings.max_retry_secs = value === '' || !Number.isFinite(Number(value)) ? null : Math.round(Number(value) * retryUnit.value)
  },
})
/** Keeps the number that is shown when the unit changes. */
function setRetryUnit(event: Event): void {
  const shown = retry.value
  retryUnit.value = Number((event.target as HTMLSelectElement).value)
  retry.value = shown
}
function retryText(secs: number | null): string {
  if (secs === null) return 'as long as KumoMTA does by itself'
  const [n, name] = secs % 86400 === 0 ? [secs / 86400, 'day'] : secs % 3600 === 0 ? [secs / 3600, 'hour'] : [secs / 60, 'minute']
  return `for ${n} ${name}${n === 1 ? '' : 's'}`
}
const ready = ref(false)
const initial = ref('')
const monitorDirty = ref(false)
const dirty = computed(() => ready.value && initial.value !== JSON.stringify(settings))
useUnsavedChanges(() => dirty.value || monitorDirty.value)
const saving = ref(false)
const applies = ref<Partial<Record<keyof GlobalSettings, Applies>>>({})
/** The settings as stored that need Apply config, to tell whether saving changed them. */
const saved = ref({ bounce_domain: '', signed_return_addresses: false, record_message_events: false, cluster_throttles: false, add_message_id: false, record_message_facts: false, max_retry_secs: null as number | null })
const sharing = ref<SettingsReply['shared_limits'] | null>(null)
const records = ref<InstanceType<typeof ReturnAddressRecords> | null>(null)
const diagnoseSender = ref('')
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
  } catch (e: unknown) {
    error.value = msg(e)
  }
})
function assignSettings(reply: SettingsReply): void {
  Object.assign(settings, reply.data)
  unit.value = [86400,3600,60,1].find(n=>settings.suppression_ttl_secs%n===0) ?? 1
  const retrySecs = settings.max_retry_secs
  if (retrySecs !== null) retryUnit.value = [86400, 3600, 60].find((n) => retrySecs % n === 0) ?? 60
  initial.value = JSON.stringify(settings)
  ready.value = true
  applies.value = reply.applies
  sharing.value = reply.shared_limits
  const { bounce_domain, signed_return_addresses, record_message_events, cluster_throttles, add_message_id, record_message_facts, max_retry_secs } = reply.data
  saved.value = { bounce_domain, signed_return_addresses, record_message_events, cluster_throttles, add_message_id, record_message_facts, max_retry_secs: max_retry_secs ?? null }
}
function appliesText(name: keyof GlobalSettings): string {
  const when = applies.value[name]
  if (!when) return ''
  return when === 'apply' ? 'Takes effect after Apply config.' : 'Takes effect within 10 seconds.'
}

async function saveSettings(): Promise<void> {
  if (!ready.value || saving.value || !auth.can('settings:write')) return
  saving.value=true
  await run(async () => {
    const before = saved.value
    assignSettings(
      await apiFetch<SettingsReply>('/global-settings', { method: 'PUT', body: { ...settings } }),
    )
    void records.value?.load()
    const earlier = before.bounce_domain && saved.value.bounce_domain !== before.bounce_domain
      ? ` Later bounces to ${before.bounce_domain} are then refused, unless the configuration file names it.`
      : ''
    if (saved.value.signed_return_addresses !== before.signed_return_addresses) {
      return saved.value.signed_return_addresses
        ? 'Global settings saved. Create the DNS records below, then use Apply config to start signing return addresses. KumoMTA restarts once.' + earlier
        : 'Global settings saved. Use Apply config to stop signing return addresses. Bounces to the bounce domain are then refused, unless the configuration file names it.'
    }
    if (saved.value.bounce_domain !== before.bounce_domain) {
      return 'Global settings saved. Use Apply config to start using the new bounce domain. Later bounces to the previous one are then refused, unless the configuration file names it.'
    }
    if (saved.value.cluster_throttles !== before.cluster_throttles && sharing.value?.clustered && !sharing.value.from_file) {
      return `Global settings saved. Use Apply config to ${saved.value.cluster_throttles ? 'share sending limits between all nodes' : 'let each node count its own sending limits'}. KumoMTA restarts once, one node at a time.`
    }
    if (saved.value.max_retry_secs !== before.max_retry_secs) {
      return `Global settings saved. Use Apply config to retry mail ${retryText(saved.value.max_retry_secs)}.`
    }
    if (saved.value.record_message_facts !== before.record_message_facts) {
      return `Global settings saved. Use Apply config to ${saved.value.record_message_facts ? 'start' : 'stop'} recording how messages are handled. KumoMTA restarts once.`
    }
    if (saved.value.add_message_id !== before.add_message_id) {
      return `Global settings saved. Use Apply config to ${saved.value.add_message_id ? 'start' : 'stop'} adding a Message-ID.`
    }
    return saved.value.record_message_events === before.record_message_events
      ? 'Global settings saved'
      : `Global settings saved. Use Apply config to ${saved.value.record_message_events ? 'start' : 'stop'} recording message details.`
  })
  saving.value=false
}
function diagnose(): Promise<void> {
  return run(async () => {
    const r = await apiFetch<{ data: unknown }>('/tools/diagnose', { method: 'POST', body: { sender: diagnoseSender.value } })
    return JSON.stringify(r.data)
  })
}
</script>

<template>
  <section>
    <PageHeader
      title="Operations"
      description="Global policy settings and sender diagnostics."
    />

    <p v-if="message" class="banner banner-ok" role="status"><span>✓</span><span>{{ message }}</span></p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <div class="ops">
      <fieldset :disabled="!ready || saving || !auth.can('settings:write')">
        <legend>Global Settings</legend>
        <div data-setting="bounce_domain">
          <label>Bounce domain <input v-model="settings.bounce_domain" type="text" placeholder="bounce.{domain}" autocomplete="off" spellcheck="false" /></label>
          <p class="hint">
            Where bounces come back to. <code v-text="'{domain}'" /> stands for the sending domain, so
            <code v-text="'bounce.{domain}'" /> gives each one its own, which receivers trust more. All
            mail to these domains is taken as bounces, so use them for nothing else.
            {{ appliesText('bounce_domain') }}
          </p>
        </div>
        <div data-setting="signed_return_addresses">
          <label class="check"><input v-model="settings.signed_return_addresses" type="checkbox" /> Signed return addresses</label>
          <p class="hint">
            Replaces the return address (envelope sender) by a signed one at the bounce domain, on
            every node. With <code v-text="'{domain}'" />, only for domains with a DKIM key. Iris then knows which message bounced,
            and the sender needs no mailbox. The From address stays. In a cluster, first update all nodes.
            {{ appliesText('signed_return_addresses') }}
          </p>
          <ReturnAddressRecords v-if="auth.can('settings:read')" ref="records" />
        </div>
        <div data-setting="suppression_ttl_secs">
          <label>
            Suppression duration
            <input v-model.number="duration" type="number" min="0" :max="315360000/unit" />
          </label>
          <select v-model="unit" aria-label="Duration unit">
            <option :value="1">Seconds</option><option :value="60">Minutes</option>
            <option :value="3600">Hours</option><option :value="86400">Days</option>
          </select>
          <p class="hint">
            For new automatic suppressions; 0 never expires. Not for causes whose policy on
            <router-link to="/operations/suppression-causes">Suppression Causes</router-link> is on:
            those have their own durations. {{ appliesText('suppression_ttl_secs') }}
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
            For final refusals that blame the recipient and whose cause Iris does not recognise, or
            whose policy on <router-link to="/operations/suppression-causes">Suppression Causes</router-link>
            is off or on watch. A policy that is on decides by itself.
            {{ appliesText('auto_suppress_hard_bounces') }}
          </p>
        </div>
        <div data-setting="fbl_require_verification">
          <label class="check"><input v-model="settings.fbl_require_verification" type="checkbox" /> FBL requires verification</label>
          <p class="hint">
            Complaints suppress only if they come from a verified feedback loop.
            {{ appliesText('fbl_require_verification') }}
          </p>
        </div>
        <div data-setting="record_message_events">
          <label class="check"><input v-model="settings.record_message_events" type="checkbox" /> Record message details</label>
          <p class="hint">
            Also records when a message arrived and every failed attempt, shown in Message Search.
            <MessageEventsCost /> In a cluster, first update all nodes.
            {{ appliesText('record_message_events') }}
          </p>
        </div>
        <div data-setting="record_message_facts">
          <label class="check"><input v-model="settings.record_message_facts" type="checkbox" /> Record how messages were handled</label>
          <p class="hint">
            Keeps with every message the login and listener it came in on, the group and sending IP
            that routing chose, its DKIM signature and the configuration version, shown on the
            investigation page of a message and searchable in Message Search. Apply config restarts
            KumoMTA once for this. In a cluster, first update all nodes.
            {{ appliesText('record_message_facts') }}
          </p>
        </div>
        <div data-setting="add_message_id">
          <label class="check"><input v-model="settings.add_message_id" type="checkbox" /> Add a Message-ID to mail that has none</label>
          <p class="hint">
            Some programs, such as monitoring systems, send mail without this header, and spam filters
            count that against it. Mail that has one is not changed. In a cluster, first update all nodes.
            {{ appliesText('add_message_id') }}
          </p>
        </div>
        <div data-setting="check_dns_servers">
          <label>
            DNS servers for checks
            <input v-model.lazy="dnsServers" type="text" placeholder="this node's resolver" />
          </label>
          <p class="hint">
            Self Test, Domain Health and Add Sending Domain ask these servers, for example
            <code>1.1.1.1, 8.8.8.8</code>, so that a local cache cannot show an old record. Empty: the
            resolver of each node. Leave it empty if your host names exist only in an internal DNS.
            Blocklist lookups always use the node's resolver. {{ appliesText('check_dns_servers') }}
          </p>
        </div>
        <div data-setting="max_retry_secs">
          <label>
            Retry mail for
            <input v-model="retry" type="number" min="1" step="any" placeholder="KumoMTA's own" />
          </label>
          <select :value="retryUnit" aria-label="Retry time unit" @change="setRetryUnit">
            <option :value="60">Minutes</option><option :value="3600">Hours</option><option :value="86400">Days</option>
          </select>
          <p class="hint">
            How long a message that the receiver puts off is tried again before it is given up and
            logged as expired. From 10 minutes to 30 days; empty leaves it to KumoMTA, which gives up
            after 7 days. Counts from when the message arrived, also for mail that already waits.
            KumoMTA tries again after 20 minutes, then 40, then 80 and so on, and gives a message up
            as soon as its next attempt would come too late: under 20 minutes means no second attempt.
            In a cluster, first update all nodes.
            {{ appliesText('max_retry_secs') }}
          </p>
        </div>
        <div data-setting="cluster_throttles">
          <label class="check"><input v-model="settings.cluster_throttles" type="checkbox" /> Share sending limits between all nodes</label>
          <p class="hint">
            All nodes count together, so one node alone can send the whole number of a warm-up day.
            Otherwise each node gets an equal part. They count in Redis: while it is down, mail of a
            warm-up waits.
            {{ appliesText('cluster_throttles') }}
          </p>
          <p v-if="sharing && !sharing.clustered" class="hint">No effect now: this installation is not a cluster.</p>
          <p v-else-if="sharing?.from_file" class="hint">Already on through the configuration file of this node.</p>
        </div>
        <div v-if="auth.can('settings:write')" class="row sticky-actions"><span v-if="dirty">Unsaved changes</span><button type="button" @click="saveSettings">Save settings</button></div>
      </fieldset>

      <SystemMonitor id="system-monitor" @dirty="monitorDirty = $event" v-if="auth.can('settings:read')" />
      <fieldset v-if="auth.can('queue:read')">
        <legend>Queues</legend>
        <p class="hint">
          What is waiting on every node, and suspending, bouncing or retrying it, has its own page.
        </p>
        <router-link to="/operations/queues">Open Queues</router-link>
      </fieldset>

      <fieldset>
        <legend>Tools</legend>
        <label id="diagnose-sender">Diagnose sender <input v-model="diagnoseSender" type="text" /></label>
        <div class="row"><button type="button" @click="diagnose">Diagnose</button></div>
        <BlocklistCheck id="blocklist-lookup" v-if="auth.can('dashboard:read')" />
      </fieldset>
    </div>
  </section>
</template>

<style scoped>
.ops {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(20rem,100%), 1fr));
  gap: 1.25rem;
  align-items: start;
}
/* Long DNS records scroll in their box and do not widen the column. */
[data-setting] {
  min-width: 0;
}
.check {
  display: flex !important;
  align-items: center;
  gap: 0.5rem;
}
.hint {
  margin: 0.2rem 0 0.75rem;
  font-size: 0.8rem;
  color: var(--color-ink-soft);
}
.row {
  display: flex;
  gap: 0.5rem;
  margin-top: 0.25rem;
}
.banner {
  margin-bottom: 1rem;
}
</style>
