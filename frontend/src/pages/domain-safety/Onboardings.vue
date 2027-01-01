<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import Pager from '../../components/Pager.vue'
import { useViewQuery } from '../../composables/useViewQuery'
import { domainSection, loadDomainInventory, normalizeDomainName, type InventoryDomain } from '../../services/domainInventory'
import { ApiError } from '../../services/http'
import { startOnboarding, STATE_LABELS } from '../../services/onboarding'
import { useAuthStore } from '../../stores/auth'

const auth = useAuthStore()
const router = useRouter()
const view = useViewQuery()
const rows = ref<InventoryDomain[] | null>(null)
const unavailable = ref<string[]>([])
const selected = computed(() => normalizeDomainName(view.get('domain')))
const query = ref(view.get('q') || selected.value || '')
const page = ref(view.page())
const pageSize = 25
const domain = ref(selected.value ?? '')
const adding = ref(false)
const formError = ref('')
const busy = ref(false)
const sourceNames: Record<string, string> = { setup: 'setup', keys: 'DKIM keys', health: 'periodic health' }
const filtered = computed(() => rows.value?.filter(row => row.domain.includes(query.value.trim().toLowerCase())) ?? [])
const visible = computed(() => filtered.value.slice((page.value - 1) * pageSize, page.value * pageSize))
watch(selected, name => {
  query.value = view.get('q') || name || ''
  domain.value = name ?? ''
})
watch(query, () => { page.value = 1 })
watch([query, page], () => view.save({ q: query.value.trim(), page: page.value > 1 ? page.value : undefined }))

async function load(): Promise<void> {
  const snapshot = await loadDomainInventory(auth.can('dkim:read'))
  rows.value = snapshot.rows
  unavailable.value = snapshot.unavailable
  page.value = Math.min(page.value, Math.max(1, Math.ceil(filtered.value.length / pageSize)))
}

async function start(): Promise<void> {
  if (!auth.can('dkim:write') || busy.value) return
  busy.value = true
  formError.value = ''
  try {
    const existing = rows.value?.find(row => row.domain === normalizeDomainName(domain.value))?.setup
    if (existing && existing.state !== 'abandoned') {
      await router.push(domainSection('setup', existing.domain, auth.can)!)
      return
    }
    const result = await startOnboarding(domain.value.trim())
    await router.push(domainSection('setup', result.onboarding.domain, auth.can)!)
  } catch (e: unknown) {
    formError.value = e instanceof ApiError ? e.message : 'Could not open domain setup.'
  } finally {
    busy.value = false
  }
}

function lastCheck(row: InventoryDomain): string {
  const latest = row.health?.flatMap(check => check.checked_at ? [check.checked_at] : []).sort().at(-1)
  return latest ? new Date(latest).toLocaleString() : ''
}

function health(row: InventoryDomain): string {
  if (!row.health) return 'Unavailable'
  if (!row.health.length) return 'No periodic result'
  if (row.health.some(check => check.status === 'failing')) return 'Needs attention'
  if (row.health.some(check => check.status === 'warning')) return 'Warning'
  return row.health.every(check => check.status === 'ok') ? 'Healthy' : 'Not yet verified'
}

onMounted(load)
</script>

<template>
  <section>
    <PageHeader title="Sending Domains" description="Find a sending domain, check its health, or resume setup.">
      <template #actions>
        <button v-if="auth.can('dkim:write')" type="button" :aria-expanded="adding" @click="adding = !adding">
          {{ adding ? 'Close setup form' : 'Add domain' }}
        </button>
      </template>
    </PageHeader>

    <form v-if="adding" class="card start" @submit.prevent="start">
      <label for="onboarding-domain">Domain your mail is sent from</label>
      <div class="row">
        <input id="onboarding-domain" v-model="domain" type="text" required placeholder="news.example.com" autocomplete="off" spellcheck="false" :aria-describedby="formError ? 'onboarding-error' : 'onboarding-hint'" />
        <button type="submit" :disabled="busy || !domain.trim()">{{ busy ? 'Opening…' : 'Start or resume setup' }}</button>
      </div>
      <p v-if="formError" id="onboarding-error" class="error" role="alert">{{ formError }}</p>
      <p v-else id="onboarding-hint" class="soft">An existing setup opens at its saved step. A new domain follows the guided setup before activation.</p>
    </form>

    <p v-if="unavailable.length" role="status">
      Inventory incomplete · {{ unavailable.map(key => sourceNames[key]).join(', ') }} unavailable.
      <button type="button" class="btn-ghost" @click="load">Retry inventory</button>
    </p>
    <RouterLink v-if="selected" to="/domain-safety/onboarding">All sending domains</RouterLink>
    <label class="domain-search">Find a domain <input v-model="query" type="search" placeholder="example.com" /></label>
    <p v-if="!rows" role="status">Loading domains…</p>
    <p v-else-if="!visible.length" class="soft">
      {{ unavailable.length ? 'No matching domain in the available sources.' : 'No matching sending domains.' }}
    </p>

    <ul v-else class="list">
      <li v-for="row in visible" :key="row.domain" class="card domain-card">
        <div>
          <RouterLink :to="domainSection('health', row.domain, auth.can)!" :data-return-focus="'domain-' + row.domain">{{ row.domain }}</RouterLink>
          <p>Setup · {{ row.setup ? STATE_LABELS[row.setup.state] : row.setup === null ? 'No guided setup' : 'Unavailable' }}</p>
          <p v-if="row.setup?.pool">Group · {{ row.setup.pool }}</p>
          <p v-if="row.setup?.started_by && row.setup.updated_at">
            Started by {{ row.setup.started_by }} · updated {{ new Date(row.setup.updated_at).toLocaleString() }}
          </p>
        </div>
        <div>
          <strong>{{ health(row) }}</strong>
          <p v-if="lastCheck(row)">Last periodic check · {{ lastCheck(row) }}</p>
          <p v-if="row.keys?.length">Selectors · {{ row.keys.map(key => key.selector).join(', ') }}</p>
          <p v-else>{{ row.keys ? 'No signing key' : 'DKIM inventory unavailable' }}</p>
        </div>
        <div class="actions">
          <RouterLink v-if="row.setup" :to="domainSection('setup', row.domain, auth.can)!">{{ row.setup.state === 'in_progress' ? 'Resume setup' : 'View setup' }}</RouterLink>
          <RouterLink :to="domainSection('keys', row.domain, auth.can)!">DKIM keys</RouterLink>
          <RouterLink v-if="auth.can('mail:read')" :to="domainSection('reports', row.domain, auth.can)!">DMARC reports</RouterLink>
        </div>
      </li>
    </ul>
    <Pager v-if="filtered.length > pageSize" v-model:page="page" :page-size="pageSize" :page-size-options="[pageSize]" :total="filtered.length" />
  </section>
</template>

<style scoped>
.start label,.domain-search { display: block; font-weight: 600; }
.row { display: flex; flex-wrap: wrap; gap: .65rem; }
.row input { flex: 1; min-width: min(100%, 240px); }
.start p { margin: .5rem 0 0; }
.domain-search { max-width: 24rem; margin: 1rem 0; }
.list { list-style: none; padding: 0; display: grid; gap: .6rem; }
.domain-card { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 13rem), 1fr)); gap: .8rem; align-items: start; overflow-wrap: anywhere; }
.domain-card p { margin: .2rem 0 0; color: var(--color-ink-soft); }
.actions { display: flex; gap: .6rem; flex-wrap: wrap; }
.soft { color: var(--color-ink-soft); }
</style>
