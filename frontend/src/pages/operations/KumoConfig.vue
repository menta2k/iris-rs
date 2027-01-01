<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import {
  applyConfig,
  configStatus,
  previewConfig,
  serviceControl,
  type ApplyReply,
  type KumoPreview,
  type KumoStatus,
  type OneByOne,
  type ServiceControlResult,
} from '../../services/outbound'
import { useAuthStore } from '../../stores/auth'
import { ApiError } from '../../services/http'
import ConfigDiff from '../../components/ConfigDiff.vue'
import DeploymentPanel from '../../components/DeploymentPanel.vue'
import { fetchTests, outcomeText, runTests, type TestRun } from '../../services/simulator'

const DEFAULT_SOAK_SECS = 30
const REFRESH_MS = 3000

const auth = useAuthStore()
const preview = ref<KumoPreview | null>(null)
const status = ref<KumoStatus | null>(null)
const lastApply = ref<ApplyReply | null>(null)
const error = ref('')
const note = ref('')
const refused = ref(false)
const busy = ref(false)
const oneByOne = ref(false)
const soakSecs = ref(DEFAULT_SOAK_SECS)
const first = ref('')
const deploying = ref(false)
/** The saved tests with what is shown here. Null without tests. */
const tests = ref<TestRun | null>(null)
const testsError = ref('')
let refreshing: Promise<void> = Promise.resolve()
let latest = 0
const failedTests = computed(() => (tests.value?.data ?? []).filter((t) => !t.passed))
const panel = ref<{ load: () => Promise<void> } | null>(null)

const routeProblems = computed(() => preview.value?.route_problems ?? [])
const nodeIds = computed(() => (preview.value?.nodes ?? []).map((n) => n.node_id))
const isCluster = computed(() => nodeIds.value.length > 1)

function rollout(): OneByOne | undefined {
  if (!isCluster.value || !oneByOne.value) return undefined
  const start = nodeIds.value.filter((id) => id === first.value)
  const rest = nodeIds.value.filter((id) => id !== first.value)
  return { mode: 'one_by_one', soak_secs: soakSecs.value, order: [...start, ...rest] }
}
const behind = computed(() => status.value?.behind ?? [])

// The nodes take a configuration a few seconds after Apply.
let looking = false
const timer = setInterval(async () => {
  if (!behind.value.length || looking) return
  looking = true
  try {
    status.value = (await configStatus()).data
  } catch {
    // The last answer stays, and the next look is soon.
  } finally {
    looking = false
  }
}, REFRESH_MS)
onBeforeUnmount(() => clearInterval(timer))

const svcBusy = ref<'' | 'reload' | 'restart'>('')
const svcNote = ref('')

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

/** Runs the saved tests for what is shown, if there are any. */
async function test(turn: number): Promise<void> {
  tests.value = null
  testsError.value = ''
  if (!auth.can('routing:read')) return
  let run: TestRun | null = null
  let problem = ''
  try {
    run = (await fetchTests()).length ? await runTests('pending') : null
    if (run && run.revision !== preview.value?.revision) {
      problem = 'the configuration changed meanwhile. Reload this page'
    }
  } catch (e: unknown) {
    problem = messageOf(e)
  }
  if (turn !== latest) return
  tests.value = problem ? null : run
  testsError.value = problem
}

/** What to ask before Apply, if anything. */
function doubt(): string {
  const failed = failedTests.value.length
  const found = [
    routeProblems.value.length ? 'Some nodes cannot send from all addresses.' : '',
    testsError.value ? 'The saved tests could not be run.' : '',
    failed ? `${failed} of ${tests.value?.data.length} saved tests give another result than expected.` : '',
  ].filter(Boolean)
  return found.length ? `${found.join(' ')} Apply anyway?` : ''
}

async function load(turn: number): Promise<void> {
  error.value = ''
  try {
    preview.value = await previewConfig()
    await test(turn)
    status.value = (await configStatus()).data
  } catch (e: unknown) {
    error.value = messageOf(e)
  }
}

function refresh(): Promise<void> {
  latest += 1
  refreshing = load(latest)
  return refreshing
}

async function apply(): Promise<void> {
  if (!preview.value) return
  error.value = ''
  refused.value = false
  lastApply.value = null
  busy.value = true
  try {
    await refreshing
    const question = doubt()
    if (question && !(await ask(question, 'Continue'))) return
    lastApply.value = await applyConfig(preview.value.revision, note.value.trim(), rollout())
    note.value = ''
    await Promise.all([refresh(), panel.value?.load()])
  } catch (e: unknown) {
    if (e instanceof ApiError && e.code === 'REVISION_CHANGED') {
      await refresh()
      refused.value = true
    } else {
      error.value = messageOf(e)
    }
  } finally {
    busy.value = false
  }
}

function controlNote(result: ServiceControlResult): string {
  const what = result.action === 'reload' ? 'Reloaded' : 'Restarted'
  const how = result.simulated ? `Simulated: nothing was really ${what.toLowerCase()} on` : `${what} on`
  return `${how} ${result.node_id}. ${result.summary}`
}

function appliedNote(reply: ApplyReply): string {
  const published = reply.deployment_id
    ? 'Published. The nodes install it one after the other.'
    : 'Published. Every node installs it within a few seconds.'
  const how =
    reply.status === 'published'
      ? published
      : `Applied (${reply.restarted ? 'restarted' : 'reloaded'}).`
  const version = reply.version_created ? ` Saved as v${reply.version}.` : ''
  return how + version + (reply.manual_restart_required ? ' Manual restart required.' : '')
}

async function controlService(action: 'reload' | 'restart'): Promise<void> {
  error.value = ''
  svcNote.value = ''
  svcBusy.value = action
  try {
    const reply = await serviceControl(action)
    svcNote.value = controlNote(reply.data)
    await refresh()
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    svcBusy.value = ''
  }
}

onMounted(refresh)
</script>

<template>
  <section>
    <h2>KumoMTA Config</h2>
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <p v-if="refused" class="error" role="alert">
      The configuration changed since you opened this page, so nothing was applied. The changes below
      are up to date now. Review them and apply again.
    </p>

    <div v-if="status?.drift" class="banner banner-warn">
      <span>⚠️</span>
      <span>
        Pending changes not yet applied.
        <template v-if="status.restart_required">A <strong>restart</strong> will be required.</template>
        <template v-else>These will be applied by a hot <strong>reload</strong>.</template>
      </span>
    </div>
    <div v-else-if="status && !behind.length" class="banner banner-ok">
      <span>✓</span><span>Applied config is up to date.</span>
    </div>
    <div v-if="behind.length && !deploying" class="banner banner-warn" role="status">
      <span>⚠️</span>
      <span>
        Not on every node: <strong>{{ behind.join(', ') }}</strong> still
        {{ behind.length === 1 ? 'uses' : 'use' }} an earlier configuration. If this stays, apply again.
      </span>
    </div>

    <DeploymentPanel
      id="deployments"
      v-if="isCluster && auth.can('cluster:read')"
      ref="panel"
      only-current
      @active="deploying = $event"
    />

    <div v-if="auth.can('service:control')" class="card svc">
      <div class="svc-head">
        <h3>Service control</h3>
        <p class="hint">
          Reload applies the live config without dropping connections. Restart fully bounces the KumoMTA
          process (drops in-flight SMTP sessions).
        </p>
      </div>
      <div class="svc-row">
        <button type="button" :disabled="svcBusy !== ''" @click="controlService('reload')">
          {{ svcBusy === 'reload' ? 'Reloading…' : 'Reload' }}
        </button>
        <button type="button" class="danger" :disabled="svcBusy !== ''" @click="controlService('restart')">
          {{ svcBusy === 'restart' ? 'Restarting…' : 'Restart' }}
        </button>
        <span v-if="svcNote" class="ok" role="status">{{ svcNote }}</span>
      </div>
    </div>

    <div v-if="preview" class="card preview">
      <div class="meta">
        <span>Checksum <code>{{ preview.checksum.slice(0, 12) }}</code></span>
        <span :class="['badge', preview.valid ? 'badge-ok' : 'badge-off']">
          {{ preview.valid ? 'lint ok' : 'invalid' }}
        </span>
      </div>
      <ul v-if="preview.lint_issues.length" class="lint">
        <li v-for="(issue, i) in preview.lint_issues" :key="i">{{ issue }}</li>
      </ul>

      <div v-if="preview.active_version !== null">
        <h3>Changes since v{{ preview.active_version }}</h3>
        <ConfigDiff
          :changes="preview.changes"
          :notes="
            status?.drift && !preview.changes.length
              ? ['No entry differs, only the policy that Iris generates.']
              : []
          "
        />
      </div>
      <div v-if="routeProblems.length" role="alert">
        <h3>Mail that cannot be sent</h3>
        <ul class="lint">
          <li v-for="problem in routeProblems" :key="problem">{{ problem }}</li>
        </ul>
      </div>
      <div v-if="preview.nodes?.length">
        <h3>Nodes</h3>
        <ul class="nodes">
          <li v-for="n in preview.nodes" :key="n.node_id">
            {{ n.node_id }}
            <span :class="['badge', n.changed ? 'badge-warn' : 'badge-ok']">
              {{ n.restart_required ? 'Restart' : n.changed ? 'Reload' : 'No change' }}
            </span>
          </li>
        </ul>
      </div>

      <div v-if="tests || testsError">
        <h3>Saved tests</h3>
        <p v-if="testsError" class="error" role="alert">They could not be run: {{ testsError }}</p>
        <p v-else-if="tests && !failedTests.length" class="tests">
          <span class="badge badge-ok">All {{ tests.data.length }} as expected</span>
        </p>
        <template v-else-if="tests">
          <p class="tests">
            <span class="badge badge-bad">{{ failedTests.length }} of {{ tests.data.length }} not as expected</span>
            <router-link to="/tools/simulator">Policy Simulator</router-link>
          </p>
          <ul class="failed">
            <li v-for="t in failedTests" :key="t.id">
              <strong>{{ t.name }}</strong
              >: expected {{ outcomeText(t.expected) }}, but
              {{ t.actual ? `it is ${outcomeText(t.actual)}` : 'there was no time to run it' }}
            </li>
          </ul>
        </template>
        <p v-if="tests && !tests.suppressions_checked" class="tests soft">
          Suppressions were not checked, because you may not see them.
        </p>
      </div>

      <label v-if="auth.can('vmta:write')" class="note">
        Note (optional)
        <input v-model="note" type="text" maxlength="500" placeholder="Why this change is made" />
      </label>
      <fieldset
        v-if="isCluster && auth.can('vmta:write') && auth.can('cluster:write')"
        class="rollout"
      >
        <legend>Install on</legend>
        <label><input v-model="oneByOne" type="radio" :value="false" /> All nodes at once</label>
        <label>
          <input v-model="oneByOne" type="radio" :value="true" /> One node after the other, and stop at
          the first problem
        </label>
        <div v-if="oneByOne" class="rollout-options">
          <label>
            Start with
            <select v-model="first">
              <option value="">{{ nodeIds[0] }}</option>
              <option v-for="id in nodeIds.slice(1)" :key="id" :value="id">{{ id }}</option>
            </select>
          </label>
          <label>
            Seconds KumoMTA must answer before the next node
            <input v-model.number="soakSecs" type="number" min="15" max="3600" />
          </label>
        </div>
      </fieldset>
      <div class="apply-row">
        <button
          v-if="auth.can('vmta:write')"
          type="button"
          :disabled="busy || deploying || !preview.valid"
          @click="apply"
        >
          {{ busy ? 'Applying…' : 'Apply configuration' }}
        </button>
        <router-link to="/operations/config-history">History</router-link>
        <span v-if="lastApply" class="ok" role="status">{{ appliedNote(lastApply) }}</span>
      </div>

      <h3>Generated policy</h3>
      <pre class="policy">{{ preview.content }}</pre>
    </div>
  </section>
</template>

<style scoped>
section > .banner,
section > .card {
  margin-bottom: 1.25rem;
}
.preview {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1rem;
}
.meta {
  display: flex;
  align-items: center;
  gap: 0.75rem;
  font-size: 0.875rem;
  color: var(--color-ink-soft);
}
.lint {
  margin: 0;
  padding-left: 1.1rem;
  color: var(--color-danger);
  font-size: 0.875rem;
}
.preview h3 {
  margin: 0 0 0.6rem;
}
.nodes {
  display: flex;
  flex-wrap: wrap;
  gap: 0.5rem 1.5rem;
  margin: 0;
  padding: 0;
  list-style: none;
  font-size: 0.875rem;
}
.tests {
  display: flex;
  flex-wrap: wrap;
  gap: 0.75rem;
  margin: 0;
  font-size: 0.875rem;
}
.failed {
  margin: 0.5rem 0 0;
  padding-left: 1.1rem;
  list-style: disc;
  font-size: 0.875rem;
  overflow-wrap: anywhere;
}
.soft {
  margin-top: 0.4rem;
  color: var(--color-ink-soft);
}
.note {
  display: grid;
  gap: 0.25rem;
  max-width: 32rem;
  font-size: 0.875rem;
}
.rollout {
  display: grid;
  gap: 0.4rem;
  margin: 0;
  padding: 0;
  border: 0;
  font-size: 0.875rem;
}
.rollout legend {
  margin-bottom: 0.4rem;
  padding: 0;
  font-weight: 600;
}
.rollout input[type='radio'] {
  width: auto;
}
.rollout-options {
  display: flex;
  flex-wrap: wrap;
  gap: 1rem;
}
.rollout-options label {
  display: grid;
  gap: 0.25rem;
}
.apply-row {
  display: flex;
  align-items: center;
  gap: 1rem;
}
.svc {
  display: grid;
  gap: 0.75rem;
}
.svc-head .hint {
  margin: 0.25rem 0 0;
  font-size: 0.875rem;
  color: var(--color-ink-soft);
}
.svc-row {
  display: flex;
  align-items: center;
  gap: 0.75rem;
}
.svc-row .danger {
  border-color: var(--color-danger);
  color: var(--color-danger);
}
.policy {
  max-height: 26rem;
  margin: 0;
}
</style>
