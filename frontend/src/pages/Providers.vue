<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import CourseChart from '../components/CourseChart.vue'
import PageHeader from '../components/PageHeader.vue'
import RateTable from '../components/RateTable.vue'
import {
  course,
  fetchProviders,
  fetchReasons,
  fetchSources,
  fetchTimeline,
  PERIODS,
  type CoursePoint,
  type Period,
  type RateReport,
  type Reason,
} from '../services/analytics'
import { useAuthStore } from '../stores/auth'

const auth = useAuthStore()
const route = useRoute()
const given = route.query.provider
const period = ref<Period>(PERIODS.find(item => item.value === route.query.period)?.value ?? '7d')
const provider = ref(typeof given === 'string' ? given : '')
const source = ref('')

const report = ref<RateReport | null>(null)
const sources = ref<RateReport | null>(null)
const points = ref<CoursePoint[]>([])
const reasons = ref<Reason[] | null>(null)
const problem = ref('')

const KINDS = { bounced: 'Bounced', expired: 'Expired', deferred: 'Deferred' }
const providerName = computed(
  () => report.value?.rows.find((r) => r.provider === provider.value)?.name ?? provider.value,
)
const title = computed(() => {
  const where = provider.value ? providerName.value : 'All providers'
  return source.value ? `${where}, sent by ${source.value}` : where
})
/** Only the latest request may show its answer. */
let latest = 0

async function load(): Promise<void> {
  latest += 1
  const mine = latest
  problem.value = ''
  const base = { period: period.value }
  const chosen = { ...base, provider: provider.value, source: source.value }
  try {
    const [all, bySource, timeline, why] = await Promise.all([
      fetchProviders(base),
      fetchSources({ ...base, provider: provider.value }),
      fetchTimeline(chosen),
      auth.can('mail:read') ? fetchReasons(chosen) : null,
    ])
    if (mine !== latest) return
    report.value = all
    sources.value = bySource
    points.value = course(timeline, base.period)
    reasons.value = why
    // Do not stay with a choice that is no longer listed and cannot be undone.
    if (provider.value && !all.rows.some((r) => r.provider === provider.value)) provider.value = ''
    if (source.value && !bySource.rows.some((r) => r.source === source.value)) source.value = ''
  } catch (e: unknown) {
    if (mine === latest) problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}

function choose(key: string): void {
  provider.value = provider.value === key ? '' : key
  source.value = ''
}
const chooseSource = (key: string): void => {
  source.value = source.value === key ? '' : key
}

watch([period, provider, source], load)
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Providers"
      description="How Gmail, Outlook and others treat your mail, and which sending address is behind a problem."
    />
    <label class="period">
      Time
      <select v-model="period">
        <option v-for="p in PERIODS" :key="p.value" :value="p.value">{{ p.label }}</option>
      </select>
    </label>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-if="report?.counted_from" class="soft" role="status">
      Older mail is still being counted. Complete since {{ new Date(report.counted_from).toLocaleString() }}.
    </p>
    <p v-if="report && !report.deferrals_since" class="soft">
      Failed attempts are not recorded.
      <router-link v-if="auth.can('settings:read')" to="/operations/console">Turn on message details</router-link>
      to see how often providers defer mail.
    </p>
    <p v-else-if="report?.deferrals_partial" class="soft">
      Failed attempts were recorded for only a part of this time. The deferral rates are based on that part.
    </p>

    <div v-if="report" class="card block">
      <p v-if="!report.rows.length">No mail was sent in this time.</p>
      <RateTable
        v-else
        label="Provider"
        :rows="report.rows"
        :total="report.total"
        :deferrals="report.deferrals_since !== null"
        selectable
        :selected="provider"
        @select="choose"
      />
    </div>

    <template v-if="report?.rows.length">
      <h3 aria-live="polite">{{ title }}</h3>
      <div class="columns">
        <div v-if="sources" class="card block">
          <h4>By sending VMTA</h4>
          <p v-if="!sources.rows.length" class="soft">No mail was sent there in this time.</p>
          <RateTable
            v-else
            label="VMTA"
            :rows="sources.rows"
            :deferrals="sources.deferrals_since !== null"
            selectable
            :selected="source"
            @select="chooseSource"
          />
        </div>
        <div class="card block">
          <h4>Over time</h4>
          <CourseChart :points="points" :hourly="period === '24h'" />
        </div>
      </div>
      <div v-if="reasons" class="card block">
        <h4>Most frequent answers</h4>
        <p class="soft">
          From the latest failures<template v-if="period === '90d'"> of the last 30 days</template>, without
          addresses and ids.
        </p>
        <p v-if="!reasons.length">No failures.</p>
        <table v-else>
          <thead>
            <tr><th>Number</th><th>Result</th><th>Answer</th></tr>
          </thead>
          <tbody>
            <tr v-for="r in reasons" :key="r.kind + r.response">
              <td>{{ r.count.toLocaleString() }}</td>
              <td>
                <span :class="['badge', r.kind === 'deferred' ? 'badge-warn' : 'badge-bad']">{{ KINDS[r.kind] }}</span>
              </td>
              <td class="answer">{{ r.response }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>
  </section>
</template>

<style scoped>
.period {
  display: grid;
  gap: 0.25rem;
  max-width: 12rem;
  margin-bottom: 1rem;
  font-size: 0.875rem;
}
.block {
  margin-bottom: 1.25rem;
  overflow-x: auto;
}
.block h4 {
  margin: 0 0 0.75rem;
}
.columns {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(30rem, 100%), 1fr));
  align-items: start;
  gap: 1.25rem;
}
.columns > * {
  min-width: 0;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
}
.answer {
  min-width: 14rem;
  overflow-wrap: anywhere;
  white-space: normal;
  font-size: 0.8125rem;
}
</style>
