<script setup lang="ts">
import { computed, ref } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import PageHeader from '../../components/PageHeader.vue'

type CheckStatus = 'pass' | 'warn' | 'fail' | 'unknown'
type AggregateVerdict = 'healthy' | 'warnings' | 'failures'
type CheckCategory = 'dns' | 'dkim' | 'spf' | 'dmarc' | 'tls' | 'routing' | 'services'

interface CheckResult {
  category: CheckCategory
  target_label: string
  check_name: string
  status: CheckStatus
  observed?: string
  hint?: string
}

interface CheckGroup {
  category: CheckCategory
  results: CheckResult[]
  empty_reason?: string
}

interface Counts {
  pass: number
  warn: number
  fail: number
  unknown: number
}

interface SelfTestReport {
  verdict: AggregateVerdict
  generated_at: string
  duration_ms: number
  counts: Counts
  groups: CheckGroup[]
}

const report = ref<SelfTestReport | null>(null)
const error = ref('')
const busy = ref(false)

const CATEGORY_LABELS: Record<CheckCategory, string> = {
  dns: 'DNS',
  dkim: 'DKIM',
  spf: 'SPF',
  dmarc: 'DMARC',
  tls: 'TLS',
  routing: 'Routes between nodes',
  services: 'KumoMTA and rspamd on each node',
}

const VERDICT_LABELS: Record<AggregateVerdict, string> = {
  healthy: 'Healthy',
  warnings: 'Warnings',
  failures: 'Failures',
}

const STATUS_MARKS: Record<CheckStatus, string> = {
  pass: '✓',
  warn: '!',
  fail: '✗',
  unknown: '?',
}

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function run(): Promise<void> {
  error.value = ''
  busy.value = true
  report.value = null
  try {
    const reply = await apiFetch<{ data: SelfTestReport; dns_servers?: string[] }>('/tools/self-test', { method: 'POST' })
    report.value = reply.data
    dnsServers.value = reply.dns_servers ?? []
  } catch (e: unknown) {
    error.value = messageOf(e)
  } finally {
    busy.value = false
  }
}

const dnsServers = ref<string[]>([])
const dnsSource = computed(() =>
  dnsServers.value.length ? dnsServers.value.join(', ') : "this node's resolver",
)
const generatedAt = computed(() =>
  report.value ? new Date(report.value.generated_at).toLocaleString() : '',
)

/** Results grouped by target within a category, for the per-item display. */
function byTarget(group: CheckGroup): { label: string; results: CheckResult[] }[] {
  const order: string[] = []
  const map = new Map<string, CheckResult[]>()
  for (const r of group.results) {
    if (!map.has(r.target_label)) {
      map.set(r.target_label, [])
      order.push(r.target_label)
    }
    map.get(r.target_label)!.push(r)
  }
  return order.map((label) => ({ label, results: map.get(label)! }))
}
</script>

<template>
  <section>
    <PageHeader
      title="Self Test"
      description="Run a full, read-only health check of this system's DNS, DKIM, SPF, DMARC, TLS and routes between nodes against the current configuration. Nothing is changed."
    />
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <div class="actions">
      <button type="button" :disabled="busy" @click="run">
        {{ busy ? 'Running self test…' : 'Run self test' }}
      </button>
      <span v-if="busy" class="hint">Running many DNS and TLS lookups — this can take a little while.</span>
      <span v-else-if="report" class="hint">Last run {{ generatedAt }} · {{ report.duration_ms }} ms · DNS answers from {{ dnsSource }}</span>
    </div>

    <div v-if="busy && !report" class="card" aria-live="polite">
      <p class="running">Checking the live configuration…</p>
    </div>

    <template v-if="report">
      <div class="card summary">
        <span :class="['badge', `verdict-${report.verdict}`]">{{ VERDICT_LABELS[report.verdict] }}</span>
        <span class="counts">
          <span class="ok">{{ report.counts.pass }} pass</span>
          <span class="warnx">{{ report.counts.warn }} warn</span>
          <span class="bad">{{ report.counts.fail }} fail</span>
          <span class="unk">{{ report.counts.unknown }} unknown</span>
        </span>
      </div>

      <div v-for="group in report.groups" :key="group.category" class="card group">
        <h3>{{ CATEGORY_LABELS[group.category] }}</h3>
        <p v-if="group.empty_reason" class="detail empty">{{ group.empty_reason }}</p>
        <div v-for="target in byTarget(group)" :key="target.label" class="target">
          <h4>{{ target.label }}</h4>
          <ul>
            <li v-for="(r, i) in target.results" :key="i">
              <span :class="['mark', r.status]" :title="r.status">{{ STATUS_MARKS[r.status] }}</span>
              <span class="body">
                <strong>{{ r.check_name }}</strong>
                <span v-if="r.observed" class="detail">{{ r.observed }}</span>
                <span v-if="r.hint && r.status !== 'pass'" class="hint-line">{{ r.hint }}</span>
              </span>
            </li>
          </ul>
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.actions {
  display: flex;
  align-items: center;
  gap: 0.75rem;
  margin-bottom: 1.5rem;
  flex-wrap: wrap;
}
.hint {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.running {
  color: var(--color-ink-soft);
  margin: 0;
}
.summary {
  display: flex;
  align-items: center;
  gap: 1rem;
  margin-bottom: 1rem;
  flex-wrap: wrap;
}
.counts {
  display: flex;
  gap: 0.9rem;
  font-size: 0.875rem;
}
.group {
  margin-bottom: 1rem;
}
.group h3 {
  margin: 0 0 0.5rem;
}
.target {
  margin-top: 0.75rem;
}
.target h4 {
  margin: 0 0 0.35rem;
  font-size: 0.9375rem;
}
.target ul {
  list-style: none;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 0.4rem;
}
.target li {
  display: flex;
  gap: 0.6rem;
  align-items: baseline;
}
.body {
  display: flex;
  flex-direction: column;
  gap: 0.15rem;
}
.mark {
  font-weight: 700;
  width: 1rem;
  text-align: center;
}
.mark.pass,
.ok {
  color: var(--color-ok, #15803d);
}
.mark.warn,
.warnx {
  color: var(--color-warn, #b45309);
}
.mark.fail,
.bad {
  color: var(--color-bad, #b91c1c);
}
.mark.unknown,
.unk {
  color: var(--color-ink-soft);
}
.detail {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.detail.empty {
  font-style: italic;
}
.hint-line {
  font-size: 0.8125rem;
}
.verdict-healthy {
  background: var(--color-ok, #15803d);
  color: #fff;
}
.verdict-warnings {
  background: var(--color-warn, #b45309);
  color: #fff;
}
.verdict-failures {
  background: var(--color-bad, #b91c1c);
  color: #fff;
}
</style>
