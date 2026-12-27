<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { fetchDashboardStats, type DashboardStats } from '../services/dashboard'
import { ApiError } from '../services/http'

const stats = ref<DashboardStats | null>(null)
const error = ref('')
const loading = ref(true)

onMounted(async () => {
  try {
    stats.value = await fetchDashboardStats()
  } catch (e: unknown) {
    error.value = e instanceof ApiError ? e.message : 'Failed to load statistics'
  } finally {
    loading.value = false
  }
})

// --- formatting helpers ---
function fmt(n: number): string {
  return n.toLocaleString()
}

function formatBytes(n: number): string {
  if (n <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB']
  const i = Math.min(units.length - 1, Math.floor(Math.log(n) / Math.log(1024)))
  const v = n / 1024 ** i
  return `${v >= 100 || i === 0 ? Math.round(v) : v.toFixed(1)} ${units[i]}`
}

function pct(part: number, whole: number): number {
  return whole > 0 ? (part / whole) * 100 : 0
}

// Delivery-rate headline: delivered / (delivered + bounced + expired), as on Providers.
const deliveryRate = computed(() => {
  const t = stats.value?.by_type ?? []
  const n = (k: string): number => t.find((x) => x.label === k)?.count ?? 0
  const delivered = n('Delivery')
  const finished = delivered + n('Bounce') + n('Expiration')
  return finished > 0 ? Math.round(pct(delivered, finished)) : null
})

/** Mail logs hold final results only. */
const LOGGED = ['Delivery', 'Bounce', 'Expiration']
const logsOf = (type: string): object => ({
  path: '/operations/mail-logs',
  query: LOGGED.includes(type) ? { kind: type } : {},
})

// Largest total across domain+VMTA breakdowns, for a shared bar scale.
const domainMax = computed(() =>
  Math.max(1, ...(stats.value?.top_domains ?? []).map((d) => d.total)),
)
const vmtaMax = computed(() => Math.max(1, ...(stats.value?.by_vmta ?? []).map((d) => d.total)))
const classMax = computed(() =>
  Math.max(1, ...(stats.value?.by_classification ?? []).map((c) => c.count)),
)
const sizeMax = computed(() =>
  Math.max(1, ...(stats.value?.size_histogram ?? []).map((b) => b.count)),
)

// Volume time-series as responsive CSS columns (no SVG scaling distortion).
interface VolCol {
  dPct: number
  boPct: number
  otPct: number
  bucket: string
  total: number
}
const volMax = computed(() =>
  Math.max(1, ...(stats.value?.volume ?? []).map((b) => b.delivered + b.bounced + b.other)),
)
const volCols = computed<VolCol[]>(() =>
  (stats.value?.volume ?? []).map((b) => {
    const m = volMax.value
    return {
      dPct: (b.delivered / m) * 100,
      boPct: (b.bounced / m) * 100,
      otPct: (b.other / m) * 100,
      bucket: b.bucket,
      total: b.delivered + b.bounced + b.other,
    }
  }),
)

function hourLabel(iso: string): string {
  const dt = new Date(iso)
  return dt.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit' })
}
</script>

<template>
  <section class="stats">
    <p v-if="error" class="muted">{{ error }}</p>
    <p v-else-if="loading" class="muted">Loading statistics…</p>

    <p v-else-if="stats && !stats.by_type.length && !stats.volume.length && !stats.top_domains.length && !stats.by_vmta.length && !stats.by_classification.length && !stats.size_histogram.length" class="muted">Statistics will appear as mail is processed.</p>
    <template v-else-if="stats">
      <!-- Delivery rate: status breakdown, every slice carries a label + count. -->
      <div class="grid">
        <div class="card chart">
          <header>
            <h4>Delivery outcomes</h4>
            <span v-if="deliveryRate !== null" class="headline">{{ deliveryRate }}% delivered</span>
          </header>
          <ul class="legendbars">
            <li v-for="t in stats.by_type" :key="t.label">
              <router-link :to="logsOf(t.label)" class="lb-row">
                <span class="lb-label">
                  <span class="dot" :class="`k-${t.label}`" aria-hidden="true"></span>
                  {{ t.label }}
                </span>
                <span class="lb-track">
                  <span class="lb-fill" :class="`k-${t.label}`" :style="{ width: pct(t.count, stats.by_type.reduce((a, b) => a + b.count, 0)) + '%' }"></span>
                </span>
                <span class="lb-count">{{ fmt(t.count) }}</span>
              </router-link>
            </li>
          </ul>
        </div>

        <!-- Volume over time: stacked columns (delivered / bounced / other). -->
        <div class="card chart">
          <header><h4>Volume over time</h4><span class="sub">by hour · delivered vs failed</span></header>
          <div v-if="volCols.length" class="vol" role="img" aria-label="Mail volume per hour by outcome">
            <div
              v-for="(c, i) in volCols"
              :key="i"
              class="vol-col"
              :title="`${hourLabel(c.bucket)} — ${fmt(c.total)} events`"
            >
              <span class="vol-seg seg-other" :style="{ height: c.otPct + '%' }"></span>
              <span class="vol-seg seg-bounced" :style="{ height: c.boPct + '%' }"></span>
              <span class="vol-seg seg-delivered" :style="{ height: c.dPct + '%' }"></span>
            </div>
          </div>
          <p v-else class="muted">No events yet.</p>
          <div class="legend">
            <span><span class="dot seg-delivered" aria-hidden="true"></span>Delivered</span>
            <span><span class="dot seg-bounced" aria-hidden="true"></span>Bounced</span>
            <span><span class="dot seg-other" aria-hidden="true"></span>Other</span>
          </div>
        </div>
      </div>

      <div class="grid">
        <!-- Top destination domains, split by outcome. Click to drill into logs. -->
        <div class="card chart">
          <header><h4>Top destination domains</h4></header>
          <ul class="obars">
            <li v-for="d in stats.top_domains" :key="d.label">
              <router-link :to="{ path: '/operations/mail-logs', query: { domain: d.label } }" class="ob-row">
                <span class="ob-label mono">{{ d.label }}</span>
                <span class="ob-track" :title="`${fmt(d.delivered)} delivered · ${fmt(d.bounced)} bounced · ${fmt(d.deferred)} deferred`">
                  <span class="seg-delivered" :style="{ width: pct(d.delivered, domainMax) + '%' }"></span>
                  <span class="seg-bounced" :style="{ width: pct(d.bounced, domainMax) + '%' }"></span>
                  <span class="seg-other" :style="{ width: pct(d.deferred, domainMax) + '%' }"></span>
                </span>
                <span class="ob-count">{{ fmt(d.total) }}</span>
              </router-link>
            </li>
            <li v-if="!stats.top_domains.length" class="muted">No domain data.</li>
          </ul>
        </div>

        <!-- Per-VMTA (egress source) volume, split by outcome. -->
        <div class="card chart">
          <header><h4>Per-VMTA delivery</h4><span class="sub">egress source</span></header>
          <ul class="obars">
            <li v-for="v in stats.by_vmta" :key="v.label">
              <div class="ob-row static">
                <span class="ob-label mono">{{ v.label }}</span>
                <span class="ob-track" :title="`${fmt(v.delivered)} delivered · ${fmt(v.bounced)} bounced · ${fmt(v.deferred)} deferred`">
                  <span class="seg-delivered" :style="{ width: pct(v.delivered, vmtaMax) + '%' }"></span>
                  <span class="seg-bounced" :style="{ width: pct(v.bounced, vmtaMax) + '%' }"></span>
                  <span class="seg-other" :style="{ width: pct(v.deferred, vmtaMax) + '%' }"></span>
                </span>
                <span class="ob-count">{{ fmt(v.total) }}</span>
              </div>
            </li>
            <li v-if="!stats.by_vmta.length" class="muted">No VMTA data.</li>
          </ul>
        </div>
      </div>

      <div class="grid">
        <!-- Classification / failure reasons (includes rspamd spam_block). -->
        <div class="card chart">
          <header><h4>Failure &amp; spam reasons</h4><span class="sub">bounce classification · rspamd</span></header>
          <ul class="mbars">
            <li v-for="c in stats.by_classification" :key="c.label">
              <span class="mb-label mono" :class="{ spam: c.label === 'spam_block' }">{{ c.label }}</span>
              <span class="mb-track"><span class="mb-fill" :style="{ width: pct(c.count, classMax) + '%' }"></span></span>
              <span class="mb-count">{{ fmt(c.count) }}</span>
            </li>
            <li v-if="!stats.by_classification.length" class="muted">No failures recorded.</li>
          </ul>
        </div>

        <!-- Message-size histogram + average. -->
        <div class="card chart">
          <header>
            <h4>Message sizes</h4>
            <span v-if="stats.avg_size_bytes > 0" class="sub">avg {{ formatBytes(stats.avg_size_bytes) }}</span>
          </header>
          <ul class="mbars">
            <li v-for="b in stats.size_histogram" :key="b.label">
              <span class="mb-label">{{ b.label }}</span>
              <span class="mb-track"><span class="mb-fill size" :style="{ width: pct(b.count, sizeMax) + '%' }"></span></span>
              <span class="mb-count">{{ fmt(b.count) }}</span>
            </li>
            <li v-if="!stats.size_histogram.length" class="muted">No size data yet — sizes are captured from new mail events.</li>
          </ul>
        </div>
      </div>
    </template>
  </section>
</template>

<style scoped>
.stats {
  margin-top: 0.5rem;
  /* Reserve space so arriving charts don't shift the page (low CLS). */
  min-height: 22rem;
  /* Vuexy chart palette: violet-led, soft semantic hues, muted gray for the
     neutral "other" series (matches Vuexy's ApexCharts demos). */
  --c-primary: #7367f0;
  --c-primary-soft: #9e95f5;
  --c-delivered: #28c76f;
  --c-bounced: #ea5455;
  --c-warning: #ff9f43;
  --c-info: #00cfe8;
  --c-other: #82868b;
}
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(22rem,100%), 1fr));
  gap: 1rem;
  margin-bottom: 1rem;
}
.chart {
  padding: 1.1rem 1.3rem;
}
.chart header {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 0.75rem;
  margin-bottom: 0.9rem;
}
.chart h4 {
  margin: 0;
  font-size: 0.95rem;
}
.headline {
  font-size: 0.95rem;
  font-weight: 700;
  color: var(--color-success);
  font-variant-numeric: tabular-nums;
}
.sub {
  font-size: 0.75rem;
  color: var(--color-ink-faint);
}
.muted {
  color: var(--color-ink-faint);
  font-size: 0.8125rem;
}
.mono {
  font-family: var(--font-mono);
  font-size: 0.78rem;
}

/* Delivery-outcome legend bars */
.legendbars,
.obars,
.mbars {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 0.5rem;
}
.lb-row,
.ob-row,
.mbars li {
  display: grid;
  grid-template-columns: 7.5rem minmax(0, 1fr) 4.5rem;
  align-items: center;
  gap: 0.6rem;
  text-decoration: none;
  color: inherit;
}
.lb-row:hover,
.ob-row:not(.static):hover {
  text-decoration: none;
}
.lb-row:hover .lb-label,
.ob-row:not(.static):hover .ob-label {
  color: var(--color-brand-300);
}
.lb-label {
  display: flex;
  align-items: center;
  gap: 0.4rem;
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
}
.lb-track,
.mb-track {
  height: 0.55rem;
  background: var(--color-canvas);
  border-radius: 999px;
  overflow: hidden;
}
.lb-fill,
.mb-fill {
  display: block;
  height: 100%;
  /* Vuexy pill caps */
  border-radius: 999px;
  background: var(--c-primary);
}
.mb-fill.size {
  background: var(--c-info);
}
.lb-count,
.ob-count,
.mb-count {
  text-align: right;
  font-size: 0.8125rem;
  font-variant-numeric: tabular-nums;
  color: var(--color-ink);
}

/* Stacked outcome track (domains / VMTA) */
.ob-track {
  display: flex;
  gap: 2px;
  height: 0.7rem;
  align-items: stretch;
}
.ob-track > span {
  border-radius: 0.2rem;
  min-width: 0;
}
.ob-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--color-ink-soft);
}
.mb-label {
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.mb-label.spam {
  color: var(--color-danger);
}

/* Status color semantics, shared across charts (Vuexy hues) */
.seg-delivered,
.dot.seg-delivered {
  background: var(--c-delivered);
}
.seg-bounced,
.dot.seg-bounced {
  background: var(--c-bounced);
}
.seg-other,
.dot.seg-other {
  background: var(--c-other);
}
.k-Delivery {
  background: var(--c-delivered);
}
.k-Bounce {
  background: var(--c-bounced);
}
.k-Expiration,
.k-TransientFailure {
  background: var(--c-warning);
}
.k-Other {
  background: var(--c-other);
}
.dot {
  width: 0.6rem;
  height: 0.6rem;
  border-radius: 50%;
  flex-shrink: 0;
  display: inline-block;
}

/* Volume columns (CSS, responsive). Solid Vuexy hues + 2px surface gaps
   between segments; the per-column tooltip + legend carry identity. */
.vol {
  width: 100%;
  height: 120px;
  display: flex;
  align-items: flex-end;
  gap: 3px;
}
.vol-col {
  flex: 1;
  min-width: 0;
  height: 100%;
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
  gap: 2px;
}
.vol-seg {
  display: block;
  width: 100%;
  border-radius: 2px;
}
.vol-seg.seg-delivered {
  background: var(--c-delivered);
}
.vol-seg.seg-other {
  background: var(--c-other);
}
.vol-seg.seg-bounced {
  background: var(--c-bounced);
}
.legend {
  display: flex;
  gap: 1rem;
  margin-top: 0.7rem;
  font-size: 0.75rem;
  color: var(--color-ink-soft);
}
.legend span {
  display: flex;
  align-items: center;
  gap: 0.35rem;
}
</style>
