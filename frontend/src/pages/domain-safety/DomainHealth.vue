<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import DkimRotation from '../../components/DkimRotation.vue'
import { useViewQuery } from '../../composables/useViewQuery'
import PageHeader from '../../components/PageHeader.vue'
import {
  checkDomain,
  fetchDomainChanges,
  fetchDomainHealth,
  type DomainChange,
  type DomainHealth,
  type HealthStatus,
} from '../../services/domainHealth'
import { ApiError } from '../../services/http'
import { useAuthStore } from '../../stores/auth'

const STATUS: Record<HealthStatus, { mark: string; label: string }> = {
  ok: { mark: '✓', label: 'OK' },
  warning: { mark: '!', label: 'Warning' },
  failing: { mark: '✕', label: 'Failing' },
  unknown: { mark: '?', label: 'Unknown' },
}
const ORDER: HealthStatus[] = ['failing', 'warning', 'unknown', 'ok']

const auth = useAuthStore()
const writable = computed(() => auth.can('dkim:write'))
const domains = ref<DomainHealth[] | null>(null)
const error = ref('')
const checking = ref('')
const open = ref('')
const changes = ref<DomainChange[]>([])
const changesError = ref('')

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const when = (at: string): string => new Date(at).toLocaleString()
const domain = useViewQuery().get('domain')
const sorted = computed(() =>
  (domains.value ?? []).filter(row => !domain || row.domain === domain).sort(
    (a, b) => ORDER.indexOf(a.status) - ORDER.indexOf(b.status) || a.domain.localeCompare(b.domain),
  ),
)

async function load(): Promise<void> {
  try {
    domains.value = await fetchDomainHealth()
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
async function loadChanges(domain: string): Promise<void> {
  changes.value = []
  changesError.value = ''
  try {
    const found = await fetchDomainChanges(domain)
    if (open.value === domain) changes.value = found
  } catch (e: unknown) {
    changesError.value = text(e)
  }
}
async function toggle(domain: string): Promise<void> {
  open.value = open.value === domain ? '' : domain
  if (open.value) await loadChanges(domain)
}
async function check(domain: string): Promise<void> {
  checking.value = domain
  let failed = ''
  try {
    await checkDomain(domain)
  } catch (e: unknown) {
    failed = text(e)
  }
  await load()
  if (failed) error.value = failed
  if (open.value === domain) await loadChanges(domain)
  checking.value = ''
}
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Domain Health"
      description="What receivers find in the DNS about your sending domains. Checked at least every 6 hours."
    />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!domains && !error" class="soft">Loading domains…</p>
    <p v-else-if="domains && !domains.length" class="soft">
      There are no sending domains yet. <RouterLink to="/domain-safety/dkim">Add one with DKIM</RouterLink>.
    </p>

    <p v-if="domain && domains && !sorted.length" role="status">No health record is available for {{ domain }}.</p>
    <RouterLink v-if="domain" to="/domain-safety/health">All sending domains</RouterLink>
    <article v-for="d in sorted" :key="d.id" class="card">
      <header>
        <h3>{{ d.domain }}</h3>
        <span class="status" :class="d.status"><span aria-hidden="true">{{ STATUS[d.status].mark }}</span> {{ STATUS[d.status].label }}</span>
        <span class="soft grow">{{ d.checked_at ? `checked ${when(d.checked_at)}` : 'not checked yet' }}</span>
        <button v-if="writable" type="button" class="btn-ghost" :disabled="checking !== ''" @click="check(d.domain)">
          {{ checking === d.domain ? 'Checking…' : 'Check now' }}
        </button>
        <button type="button" class="btn-ghost" :aria-expanded="open === d.domain" @click="toggle(d.domain)">
          {{ open === d.domain ? 'Less' : 'Key and history' }}
        </button>
      </header>
      <ul class="checks">
        <li v-for="c in d.results" :key="c.check">
          <span class="status" :class="c.status"><span aria-hidden="true">{{ STATUS[c.status].mark }}</span> {{ c.check.toUpperCase() }}<span class="sr-only">: {{ STATUS[c.status].label }}</span></span>
          <div>
            <p class="detail">{{ c.detail }}</p>
            <p v-if="c.last_known" class="soft">Before: {{ STATUS[c.last_known].label }}. Iris could not tell this time.</p>
            <p v-else-if="c.advice" class="soft">{{ c.advice }}</p>
            <p v-if="c.expected" class="soft">TXT <code>{{ c.expected.name }}</code> <code>{{ c.expected.value }}</code></p>
          </div>
        </li>
      </ul>
      <div v-if="open === d.domain" class="more">
        <DkimRotation :domain="d" :writable="writable" @changed="load" />
        <div>
          <h4>What changed</h4>
          <p v-if="changesError" class="error" role="alert">{{ changesError }}</p>
          <p v-else-if="!changes.length" class="soft">Nothing so far.</p>
          <ul v-else class="changes">
            <li v-for="c in changes" :key="c.at + c.detail"><time :datetime="c.at">{{ when(c.at) }}</time> {{ c.detail }}</li>
          </ul>
        </div>
      </div>
    </article>
  </section>
</template>

<style scoped>
.card { margin-bottom: 14px; }
header { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
h3 { margin: 0; overflow-wrap: anywhere; }
.grow { flex: 1; }
.checks, .changes { list-style: none; margin: 12px 0 0; padding: 0; display: grid; gap: 10px; }
.checks li { display: grid; grid-template-columns: 90px minmax(0, 1fr); gap: 10px; }
.checks p { margin: 0; overflow-wrap: anywhere; }
.status { font-weight: 600; white-space: nowrap; }
.status.ok { color: var(--color-success); }
.status.warning { color: var(--color-warn); }
.status.failing { color: var(--color-danger); }
.status.unknown, .soft { color: var(--color-ink-soft); }
.more { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 320px), 1fr)); gap: 20px; margin-top: 16px; padding-top: 14px; border-top: 1px solid var(--color-line); }
.more h4 { margin: 0 0 6px; }
.changes { margin: 0; }
time { color: var(--color-ink-soft); margin-right: 6px; }
.error { color: var(--color-danger); }
</style>
