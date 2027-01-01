<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRoute } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import OnboardingTests from '../../components/onboarding/OnboardingTests.vue'
import { ApiError } from '../../services/http'
import {
  abandonOnboarding, activateOnboarding, chooseOnboarding, fetchOnboarding, simulateOnboarding,
  STATE_LABELS, type Choices, type OnboardingView, type SimulationResult, type Step, type StepKey, type StepStatus,
} from '../../services/onboarding'
import { listResource } from '../../services/outbound'
import { useAuthStore } from '../../stores/auth'

interface Listener { id: string; name: string; kind: string; allowed_from_domains?: string[] }

const MARK: Record<StepStatus, { mark: string; label: string }> = {
  done: { mark: '✓', label: 'Done' },
  warning: { mark: '!', label: 'Needs attention' },
  missing: { mark: '○', label: 'To do' },
  unknown: { mark: '?', label: 'Not known yet' },
}
/** The steps that can be left out. */
const OPTIONAL: StepKey[] = ['dmarc', 'bounce_domain']
const RECORD: Record<string, string> = { ok: 'Published', warning: 'Needs attention', failing: 'Missing or wrong', unknown: 'Not checked' }

const auth = useAuthStore()
const domain = String(useRoute().params.domain)
const view = ref<OnboardingView | null>(null)
const error = ref('')
const notice = ref('')
const stepError = ref('')
const busy = ref('')
const open = ref<StepKey | ''>('')
const groups = ref<string[]>([])
const listeners = ref<Listener[]>([])
const pool = ref('')
const chosen = ref<string[]>([])
const simulation = ref<SimulationResult | null>(null)
const leaving = ref(false)
const remove = ref<string[]>([])
const copied = ref('')

const canRoute = computed(() => auth.can('routing:write'))
const o = computed(() => view.value?.onboarding)
const live = computed(() => o.value?.state === 'in_progress' || o.value?.state === 'active')
const done = computed(() => view.value?.steps.filter((s) => s.status === 'done').length ?? 0)
/** The required steps that are not done. */
const open_steps = computed(() => view.value?.steps.filter((s) => s.required && s.status !== 'done' && s.status !== 'warning') ?? [])
/** Only a listener with a list needs the domain put on it. */
const listed = computed(() => listeners.value.filter((l) => l.allowed_from_domains?.length))
const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')

function show(next: OnboardingView): void {
  view.value = next
  pool.value = next.onboarding.pool ?? ''
  chosen.value = [...next.onboarding.listeners]
  if (!open.value) open.value = next.next_step ?? ''
}
async function load(): Promise<void> {
  try {
    show(await fetchOnboarding(domain))
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
/** Options for the choices; without the right to read them the steps still show. */
async function loadOptions(): Promise<void> {
  if (!auth.can('vmta:read')) return
  const [g, l] = await Promise.allSettled([
    listResource<{ name: string }>('/vmta-groups'),
    listResource<Listener>('/listeners'),
  ])
  if (g.status === 'fulfilled') groups.value = g.value.map((x) => x.name)
  if (l.status === 'fulfilled') listeners.value = l.value.filter((x) => x.kind === 'submission')
}
async function act(name: string, work: () => Promise<OnboardingView | void>, said = ''): Promise<void> {
  busy.value = name
  stepError.value = ''
  notice.value = ''
  try {
    const next = await work()
    if (next) show(next)
    notice.value = said
  } catch (e: unknown) {
    stepError.value = text(e)
  } finally {
    busy.value = ''
  }
}
const choose = (choices: Choices, said = 'Saved.'): Promise<void> => act('save', () => chooseOnboarding(domain, choices), said)
const recheck = (): Promise<void> => act('check', () => fetchOnboarding(domain))
function skip(key: string, on: boolean): Promise<void> {
  const rest = (o.value?.skipped ?? []).filter((s) => s !== key)
  return choose({ skipped: on ? [...rest, key] : rest }, on ? 'Left out. You can come back to it later.' : 'Saved.')
}
const simulate = (): Promise<void> => act('simulate', async () => { simulation.value = await simulateOnboarding(domain) })
const activate = (): Promise<void> =>
  act('activate', () => activateOnboarding(domain), 'Activated. Use Apply config to make it live on the mail servers.')
async function abandon(): Promise<void> {
  await act('abandon', async () => { await abandonOnboarding(domain, remove.value) }, 'The setup was abandoned.')
  leaving.value = false
  await load()
}
async function copy(value: string): Promise<void> {
  await navigator.clipboard?.writeText(value)
  copied.value = value
}
function toggle(step: Step): void {
  open.value = open.value === step.key ? '' : step.key
  stepError.value = ''
}
onMounted(() => Promise.all([load(), loadOptions()]))
</script>

<template>
  <section>
    <PageHeader :title="`Set up ${domain}`" description="Each step shows what Iris finds right now. You can leave and come back at any time." />
    <p><RouterLink to="/domain-safety/onboarding">← All domains</RouterLink></p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!view && !error" class="soft">Checking the domain…</p>

    <template v-if="view && o">
      <p class="summary">
        <strong>{{ STATE_LABELS[o.state] }}</strong> · {{ done }} of {{ view.steps.length }} steps done
        <span v-if="view.pending_changes" class="warn"> · There are changes that are not applied yet: <RouterLink to="/operations/kumo-config">Apply config</RouterLink></span>
      </p>
      <p v-if="notice" class="notice" role="status">{{ notice }}</p>

      <ol class="steps">
        <li v-for="s in view.steps" :key="s.key" class="card" :class="s.status">
          <h3>
            <button type="button" class="head" :aria-expanded="open === s.key" :aria-controls="`step-${s.key}`" @click="toggle(s)">
              <span class="mark" aria-hidden="true">{{ MARK[s.status].mark }}</span>
              <span class="title">{{ s.step }}. {{ s.title }}<span v-if="OPTIONAL.includes(s.key)" class="soft"> (optional)</span></span>
              <span class="soft">{{ MARK[s.status].label }}</span>
            </button>
          </h3>
          <div v-if="open === s.key" :id="`step-${s.key}`" class="body">
            <p>{{ s.detail }}</p>
            <p v-if="stepError" class="error" role="alert">{{ stepError }}</p>

            <template v-if="s.key === 'dkim' && view.dkim">
              <p class="soft">Iris generated the key and keeps the private part encrypted. Selector <code>{{ view.dkim.selector }}</code>. To replace it later, use Key and history on <RouterLink :to="{ path: '/domain-safety/health', query: { domain, selector: view.dkim.selector } }">Domain Health</RouterLink>.</p>
            </template>

            <template v-else-if="s.key === 'dns' || s.key === 'verify'">
              <ul class="records">
                <li v-for="r in view.records" :key="r.check">
                  <strong>{{ r.check.toUpperCase() }}</strong> <span :class="['status', r.status]">{{ RECORD[r.status] }}</span>
                  <p>{{ r.type }} <code>{{ r.name }}</code></p>
                  <p v-if="r.value"><code class="value">{{ r.value }}</code>
                    <button type="button" class="btn-ghost small" @click="copy(r.value)">{{ copied === r.value ? 'Copied' : 'Copy value' }}</button></p>
                  <p v-if="r.check === 'spf' && r.value" class="soft">If the domain has an SPF record already, add these addresses to it; a domain must have only one.</p>
                  <p v-else-if="r.check !== 'dkim' && r.status !== 'ok' && (r.advice || r.detail)" class="soft">{{ r.advice || r.detail }}</p>
                </li>
              </ul>
              <button type="button" :disabled="busy !== ''" @click="recheck">{{ busy === 'check' ? 'Checking…' : 'Check the DNS again' }}</button>
              <p class="soft">A new record can take minutes to hours to be seen everywhere.</p>
            </template>

            <template v-else-if="s.key === 'dmarc' || s.key === 'bounce_domain'">
              <p v-if="s.key === 'bounce_domain'" class="soft">Signed return addresses are set for all domains in <RouterLink to="/operations/console">Global settings</RouterLink>.</p>
              <button v-if="s.key === 'dmarc'" type="button" class="btn-ghost" :disabled="busy !== ''" @click="recheck">Check the DNS again</button>
              <label v-if="canRoute && live" class="check"><input type="checkbox" :checked="o.skipped.includes(s.key)" :disabled="busy !== ''" @change="skip(s.key, ($event.target as HTMLInputElement).checked)" /> Leave this step out for now</label>
            </template>

            <form v-else-if="s.key === 'group' && canRoute && live" class="row" @submit.prevent="choose({ pool })">
              <label for="onboarding-pool">VMTA group that sends the mail of this domain</label>
              <select id="onboarding-pool" v-model="pool" required>
                <option value="" disabled>Choose a group</option>
                <option v-for="g in groups" :key="g" :value="g">{{ g }}</option>
              </select>
              <button type="submit" :disabled="busy !== '' || !pool || pool === o.pool">Save</button>
              <p v-if="!groups.length" class="soft">There is no group yet. <RouterLink to="/outbound/groups">Create one</RouterLink>.</p>
            </form>

            <template v-else-if="s.key === 'routing'">
              <p class="soft">Iris made a rule for mail whose From address is of this domain. It stays off until you activate. It is put before your other rules, so it decides for all mail of this domain; change its priority on Routing Rules if another rule should win. It is an ordinary rule on <RouterLink v-if="auth.can('routing:read')" :to="{ path: '/outbound/routing', query: { domain } }">Routing Rules</RouterLink>.</p>
              <fieldset v-if="listed.length && canRoute && live">
                <legend>Put the domain on the Allowed From list of</legend>
                <label v-for="l in listed" :key="l.id" class="check"><input v-model="chosen" type="checkbox" :value="l.id" /> {{ l.name }}</label>
                <button type="button" :disabled="busy !== ''" @click="choose({ listeners: chosen })">Save</button>
              </fieldset>
            </template>

            <template v-else-if="s.key === 'simulation'">
              <button type="button" :disabled="busy !== ''" @click="simulate">{{ busy === 'simulate' ? 'Simulating…' : 'Show what would happen' }}</button>
              <dl v-if="simulation" class="sim">
                <dt>Decision</dt><dd>{{ simulation.decision }}<template v-if="simulation.text"> — {{ simulation.text }}</template></dd>
                <dt>Group</dt><dd>{{ simulation.pool ?? 'none' }}</dd>
                <dt>Sent from</dt><dd>{{ simulation.sources.map((x) => (x.ip ? `${x.name} (${x.ip})` : x.name)).join(', ') || 'unknown' }}</dd>
                <dt>Signed for</dt><dd>{{ simulation.signatures.map((x) => `${x.domain} (${x.selector})`).join(', ') || 'not signed' }}</dd>
              </dl>
            </template>

            <OnboardingTests v-else-if="s.key === 'test' || s.key === 'delivery'" :domain="domain" :recipient="o.test_recipient ?? ''" :can-send="canRoute && live" :pending="view.pending_changes" @changed="load" />

            <template v-else-if="s.key === 'activate' && o.state === 'in_progress'">
              <p class="soft">Activating switches the rule on{{ o.listeners.length ? ' and puts the domain on the chosen Allowed From lists' : '' }}. Real mail of the domain follows it after Apply config.</p>
              <button v-if="canRoute && auth.can('vmta:write')" type="button" :disabled="busy !== '' || open_steps.length > 0" @click="activate">{{ busy === 'activate' ? 'Activating…' : 'Activate' }}</button>
              <p v-if="open_steps.length" class="soft">Still to do first: {{ open_steps.map((x) => x.title).join(', ') }}.</p>
            </template>
          </div>
        </li>
      </ol>

      <div v-if="canRoute && o.state === 'in_progress'" class="leave">
        <button v-if="!leaving" type="button" class="btn-ghost" @click="leaving = true">Abandon this setup…</button>
        <fieldset v-else>
          <legend>Abandon the setup of {{ domain }}</legend>
          <p class="soft">Only what this wizard made can be removed with it. Groups, listeners and DNS records stay.</p>
          <label v-if="o.created_rule" class="check"><input v-model="remove" type="checkbox" value="rule" /> Delete the routing rule</label>
          <label v-if="o.created_dkim" class="check"><input v-model="remove" type="checkbox" value="dkim" /> Switch the DKIM key off</label>
          <button type="button" class="btn-danger" :disabled="busy !== ''" @click="abandon">Abandon</button>
          <button type="button" class="btn-ghost" @click="leaving = false">Keep it</button>
        </fieldset>
      </div>
    </template>
  </section>
</template>

<style scoped>
.summary { margin: 12px 0; }
.steps { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
.steps .card { padding: 0; }
h3 { margin: 0; font-size: 1rem; }
.head { all: unset; box-sizing: border-box; display: flex; align-items: center; gap: 10px; width: 100%; min-height: 44px; padding: 10px 14px; cursor: pointer; border-radius: inherit; }
.head:focus-visible { outline: 2px solid var(--color-primary, #7367f0); outline-offset: 2px; }
.title { flex: 1; font-weight: 600; }
.mark { display: inline-grid; place-items: center; width: 24px; height: 24px; border-radius: 50%; border: 1px solid currentColor; font-weight: 700; flex: none; }
.done .mark { color: var(--color-success); }
.warning .mark { color: var(--color-warn); }
.missing .mark, .unknown .mark, .soft { color: var(--color-ink-soft); }
.body { padding: 0 14px 14px 48px; display: grid; gap: 8px; justify-items: start; }
.body p { margin: 0; overflow-wrap: anywhere; }
.records { list-style: none; margin: 0; padding: 0; display: grid; gap: 12px; width: 100%; }
.value { display: block; max-height: 6.5em; overflow: auto; word-break: break-all; margin-bottom: 4px; }
.status.ok { color: var(--color-success); }
.status.warning { color: var(--color-warn); }
.status.failing { color: var(--color-danger); }
.status.unknown { color: var(--color-ink-soft); }
.row { display: grid; gap: 8px; justify-items: start; }
.check { display: flex; align-items: center; gap: 8px; min-height: 32px; }
fieldset { display: grid; gap: 6px; justify-items: start; }
.sim { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 4px 14px; margin: 0; }
.sim dt { color: var(--color-ink-soft); }
.sim dd { margin: 0; overflow-wrap: anywhere; }
.leave { margin-top: 20px; }
.warn { color: var(--color-warn); }
.error { color: var(--color-danger); }
@media (max-width: 600px) { .body { padding-left: 14px; } }
</style>
