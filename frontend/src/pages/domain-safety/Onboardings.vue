<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import { ApiError } from '../../services/http'
import { fetchOnboardings, startOnboarding, STATE_LABELS, type Onboarding } from '../../services/onboarding'
import { useAuthStore } from '../../stores/auth'

const auth = useAuthStore()
const router = useRouter()
const writable = computed(() => auth.can('dkim:write'))
const list = ref<Onboarding[] | null>(null)
const error = ref('')
const domain = ref('')
const formError = ref('')
const busy = ref(false)

const text = (e: unknown): string => (e instanceof ApiError ? e.message : 'Request failed')
const when = (at: string): string => new Date(at).toLocaleString()

async function load(): Promise<void> {
  try {
    list.value = await fetchOnboardings()
    error.value = ''
  } catch (e: unknown) {
    error.value = text(e)
  }
}
async function start(): Promise<void> {
  busy.value = true
  formError.value = ''
  try {
    const view = await startOnboarding(domain.value.trim())
    await router.push(`/domain-safety/onboarding/${encodeURIComponent(view.onboarding.domain)}`)
  } catch (e: unknown) {
    formError.value = text(e)
  } finally {
    busy.value = false
  }
}
onMounted(load)
</script>

<template>
  <section>
    <PageHeader
      title="Add Sending Domain"
      description="Twelve guided steps from a new domain to mail that is signed, routed and delivered. Nothing is live for real mail before you activate it."
    />
    <form v-if="writable" class="card start" @submit.prevent="start">
      <label for="onboarding-domain">Domain your mail is sent from</label>
      <div class="row">
        <input id="onboarding-domain" v-model="domain" type="text" required placeholder="news.example.com" autocomplete="off" spellcheck="false" :aria-describedby="formError ? 'onboarding-error' : 'onboarding-hint'" />
        <button type="submit" :disabled="busy || !domain.trim()">{{ busy ? 'Starting…' : 'Start setup' }}</button>
      </div>
      <p v-if="formError" id="onboarding-error" class="error" role="alert">{{ formError }}</p>
      <p v-else id="onboarding-hint" class="soft">Iris generates the DKIM key for it. A domain that is being set up already is opened.</p>
    </form>

    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!list && !error" class="soft">Loading…</p>
    <p v-else-if="list && !list.length" class="soft">No domain was set up with this wizard yet.</p>
    <ul v-else-if="list" class="list">
      <li v-for="o in list" :key="o.domain" class="card">
        <RouterLink :to="`/domain-safety/onboarding/${encodeURIComponent(o.domain)}`">{{ o.domain }}</RouterLink>
        <span class="state" :class="o.state">{{ STATE_LABELS[o.state] }}</span>
        <span class="soft grow">{{ o.pool ? `group ${o.pool}` : 'no group yet' }}</span>
        <span class="soft">started by {{ o.started_by }}, changed {{ when(o.updated_at) }}</span>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.start label { display: block; font-weight: 600; margin-bottom: 6px; }
.row { display: flex; flex-wrap: wrap; gap: 10px; }
.row input { flex: 1; min-width: min(100%, 240px); }
.start p { margin: 8px 0 0; }
.list { list-style: none; margin: 16px 0 0; padding: 0; display: grid; gap: 10px; }
.list li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 14px; }
.list a { font-weight: 600; overflow-wrap: anywhere; }
.grow { flex: 1; }
.state { font-weight: 600; white-space: nowrap; }
.state.active { color: var(--color-success); }
.state.in_progress { color: var(--color-warn); }
.state.abandoned, .soft { color: var(--color-ink-soft); }
.error { color: var(--color-danger); }
</style>
