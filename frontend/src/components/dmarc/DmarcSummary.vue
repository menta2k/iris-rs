<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useLatestRequest } from '../../composables/useLatestRequest'
import {
  DMARC_PERIODS,
  fetchDmarcStats,
  passLevel,
  passRate,
  type DmarcShare,
  type DmarcStats,
} from '../../services/dmarc'
import { domainCounts } from '../../services/evidence'
import DmarcDays from './DmarcDays.vue'
import DmarcDispositions from './DmarcDispositions.vue'

// The reports counted together, above the list of reports. The domain is the page's
// scope (the address has it), so the list below follows it.
const props = defineProps<{ domain: string }>()

const route = useRoute()
const router = useRouter()
const reporter = ref('')
const days = ref(0)
const stats = ref<DmarcStats | null>(null)
const known = ref<string[]>([])
const loading = ref(false)
const problem = ref('')
const request = useLatestRequest()
const domainsRequest = useLatestRequest()

const total = computed(() => stats.value?.total_messages ?? 0)
const tiles = computed(() => {
  const s = stats.value
  const tile = (name: string, pass: number, word: string) => {
    const rate = passRate(pass, total.value)
    return { name, value: rate === null ? '—' : rate + '%', level: passLevel(rate), note: `${pass.toLocaleString()} ${word}` }
  }
  return [
    tile('DMARC pass', s?.dmarc_pass ?? 0, 'passed DKIM or SPF'),
    tile('SPF pass', s?.spf_pass ?? 0, 'passed'),
    tile('DKIM pass', s?.dkim_pass ?? 0, 'passed'),
  ]
})
const domains = computed(() => [...new Set([...known.value, ...(props.domain ? [props.domain] : [])])].sort())
const narrowed = computed(() => !!props.domain || !!reporter.value || days.value > 0)
const rate = (row: DmarcShare): string => {
  const value = passRate(row.pass, row.messages)
  return value === null ? '—' : value + '%'
}
const level = (row: DmarcShare) => passLevel(passRate(row.pass, row.messages))

async function load(): Promise<void> {
  const turn = request.begin()
  loading.value = true
  problem.value = ''
  try {
    const reply = await fetchDmarcStats({ domain: props.domain, reporter: reporter.value, days: days.value }, turn.signal)
    if (turn.current()) stats.value = reply
  } catch (e: unknown) {
    if (!turn.current()) return
    stats.value = null
    problem.value = e instanceof Error ? e.message : 'The statistics are unavailable.'
  } finally {
    if (turn.current()) loading.value = false
  }
}

async function loadDomains(): Promise<void> {
  const turn = domainsRequest.begin()
  try {
    const reply = await domainCounts(turn.signal)
    if (turn.current()) known.value = reply.data.map((d) => d.domain)
  } catch {
    // The list only fills the choice; the statistics say what is wrong.
  }
}

function scope(domain: string): void {
  const query = { ...route.query }
  if (domain) query.domain = domain
  else delete query.domain
  void router.replace({ path: route.path, query })
}

function reset(): void {
  reporter.value = ''
  days.value = 0
  if (props.domain) scope('')
}

watch([() => props.domain, reporter, days], load, { immediate: true })
void loadDomains()
</script>

<template>
  <section class="summary" aria-label="DMARC statistics">
    <form class="filters" @submit.prevent>
      <label>Domain
        <select :value="domain" @change="scope(($event.target as HTMLSelectElement).value)">
          <option value="">All domains</option>
          <option v-for="d in domains" :key="d" :value="d">{{ d }}</option>
        </select>
      </label>
      <label>Reporter
        <select v-model="reporter">
          <option value="">All reporters</option>
          <option v-for="r in stats?.reporters ?? []" :key="r.name" :value="r.name">{{ r.name || 'Unnamed' }}</option>
        </select>
      </label>
      <label>Period
        <select v-model.number="days">
          <option v-for="p in DMARC_PERIODS" :key="p.days" :value="p.days">{{ p.label }}</option>
        </select>
      </label>
      <button type="button" class="btn-ghost" :disabled="!narrowed" @click="reset">Reset</button>
    </form>

    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-else-if="loading && !stats" class="soft" role="status">Loading statistics…</p>
    <p v-else-if="stats && total === 0" class="soft">
      No mail is reported{{ narrowed ? ' for this choice' : ' yet' }}. Receivers send reports to the address in the
      <code>rua=</code> part of a domain's DMARC record, usually once a day.
    </p>

    <template v-if="stats && total > 0">
      <div class="tiles">
        <div class="card tile">
          <span class="name">Messages</span>
          <strong>{{ total.toLocaleString() }}</strong>
          <span class="soft">that receivers reported</span>
        </div>
        <div v-for="t in tiles" :key="t.name" class="card tile">
          <span class="name">{{ t.name }}</span>
          <strong :class="t.level">{{ t.value }}</strong>
          <span class="soft">{{ t.note }}</span>
        </div>
      </div>

      <div class="pair">
        <div class="card">
          <h4>What receivers did <span class="soft">the policy they applied</span></h4>
          <DmarcDispositions :counts="stats.dispositions" />
        </div>
        <div class="card">
          <h4>Messages per day <span class="soft">by the day a report's period began</span></h4>
          <DmarcDays :days="stats.series" />
        </div>
      </div>

      <div class="three">
        <div class="card">
          <h4>Largest sending addresses</h4>
          <table aria-label="Largest sending addresses">
            <thead><tr><th>Address</th><th class="num">Messages</th><th class="num">Passed</th><th class="num">Not</th></tr></thead>
            <tbody>
              <tr v-for="s in stats.top_sources" :key="s.ip">
                <td class="mono">{{ s.ip || '—' }}</td>
                <td class="num">{{ s.total.toLocaleString() }}</td>
                <td class="num">{{ s.pass.toLocaleString() }}</td>
                <td class="num" :class="{ bad: s.fail > 0 }">{{ s.fail.toLocaleString() }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div class="card">
          <h4>By domain</h4>
          <table aria-label="By domain">
            <thead><tr><th>Domain</th><th class="num">Messages</th><th class="num">Passed</th></tr></thead>
            <tbody>
              <tr v-for="d in stats.domains" :key="d.name">
                <td>
                  <button v-if="d.name" type="button" class="link" :aria-pressed="domain === d.name" @click="scope(domain === d.name ? '' : d.name)">{{ d.name }}</button>
                  <template v-else>—</template>
                </td>
                <td class="num">{{ d.messages.toLocaleString() }}</td>
                <td class="num" :class="level(d)">{{ rate(d) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div class="card">
          <h4>By reporter <span class="soft">choose one to see only its reports</span></h4>
          <table aria-label="By reporter">
            <thead><tr><th>Reporter</th><th class="num">Messages</th><th class="num">Passed</th></tr></thead>
            <tbody>
              <tr v-for="r in stats.reporters" :key="r.name" :class="{ chosen: reporter === r.name && !!r.name }">
                <td>
                  <button v-if="r.name" type="button" class="link" :aria-pressed="reporter === r.name" @click="reporter = reporter === r.name ? '' : r.name">{{ r.name }}</button>
                  <template v-else>Unnamed</template>
                </td>
                <td class="num">{{ r.messages.toLocaleString() }}</td>
                <td class="num" :class="level(r)">{{ rate(r) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </template>
    <h3 class="below">Received reports</h3>
  </section>
</template>

<style scoped>
.summary {
  margin-bottom: 0.75rem;
}
.filters {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 0.75rem;
  margin-bottom: 1rem;
}
.filters label {
  display: grid;
  gap: 0.25rem;
  font-size: 0.8125rem;
}
.tiles {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  gap: 0.75rem;
  margin-bottom: 0.75rem;
}
.tile {
  display: grid;
  gap: 0.15rem;
}
.tile .name {
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
}
.tile strong {
  font-size: 1.6rem;
  font-variant-numeric: tabular-nums;
}
.pair,
.three {
  display: grid;
  gap: 0.75rem;
  margin-bottom: 0.75rem;
}
.pair {
  grid-template-columns: minmax(16rem, 1fr) minmax(0, 2fr);
}
.three {
  grid-template-columns: repeat(auto-fit, minmax(19rem, 1fr));
}
.three .card {
  overflow-x: auto;
}
.three th,
.three td {
  padding: 0.5rem 0.5rem;
}
@media (max-width: 60rem) {
  .pair {
    grid-template-columns: 1fr;
  }
}
h4 {
  margin: 0 0 0.75rem;
  font-size: 0.95rem;
}
.below {
  margin: 1.25rem 0 0;
  font-size: 1rem;
}
.soft {
  color: var(--color-ink-faint);
  font-size: 0.75rem;
  font-weight: 400;
}
table {
  width: 100%;
  font-size: 0.875rem;
}
.num {
  text-align: right;
  font-variant-numeric: tabular-nums;
}
.good {
  color: var(--color-success);
}
.low {
  color: var(--color-warn);
}
.bad {
  color: var(--color-danger);
}
.chosen {
  background: var(--color-brand-50);
}
.link {
  padding: 0;
  border: 0;
  background: none;
  color: inherit;
  font: inherit;
  text-align: left;
  text-decoration: underline;
  cursor: pointer;
}
</style>
