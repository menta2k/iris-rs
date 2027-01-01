<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import PageHeader from '../../components/PageHeader.vue'
import RateTable from '../../components/RateTable.vue'
import LimitBreakdown from '../../components/LimitBreakdown.vue'
import Warmup from './Warmup.vue'
import { PERIODS, type Period } from '../../services/analytics'
import {
  checkSendingIp,
  fetchSendingIp,
  fetchSourceDependencies,
  sourceId,
  IP_STATE,
  type SendingIpDetails,
} from '../../services/sendingIps'
import { useAuthStore } from '../../stores/auth'

const auth = useAuthStore()
const route = useRoute()
const id = computed(() => sourceId(route.params.id))
const scope = computed(() => ({ vmta_id: id.value ?? undefined }))
const dependencies = ref<Awaited<ReturnType<typeof fetchSourceDependencies>> | null>(null)
const period = ref<Period>('7d')
const ip = ref<SendingIpDetails | null>(null)
const error = ref('')
const busy = ref(false)
/** Only the latest request may show its answer. */
let latest = 0

async function show(what: typeof fetchSendingIp): Promise<void> {
  const mine = ++latest
  const selected = id.value
  error.value = ''
  if (!selected) {
    error.value = 'Invalid sending source.'
    return
  }
  try {
    const answer = await what(selected, period.value)
    if (mine !== latest) return
    if (answer.vmta_id !== selected) throw new Error('The selected VMTA is unavailable.')
    ip.value = answer
  } catch (e: unknown) {
    if (mine === latest) {
      if (what === fetchSendingIp) ip.value = null
      error.value = e instanceof Error ? e.message : 'Unexpected error'
    }
  }
}
async function check(): Promise<void> {
  busy.value = true
  await show(checkSendingIp)
  busy.value = false
}
const time = (at: string): string => new Date(at).toLocaleString()

watch(period, () => show(fetchSendingIp))
watch(id, () => {
  ip.value = null
  dependencies.value = null
  void show(fetchSendingIp)
}, { immediate: true })
watch([() => ip.value?.vmta_id, () => ip.value?.name, () => auth.can('routing:read')], async (_, __, onCleanup) => {
  let current = true
  onCleanup(() => { current = false })
  dependencies.value = null
  if (!ip.value) return
  const result = await fetchSourceDependencies(ip.value, auth.can('routing:read'))
  if (current) dependencies.value = result
})
const activity = computed(() => ({ path: '/operations/messages', query: { vmta: ip.value?.name } }))
</script>

<template>
  <section>
    <PageHeader
      :title="ip ? `${ip.name} (${ip.ip})` : 'Sending IP'"
      description="What receivers, blocklists and DNS say about this address."
    >
      <template #actions>
        <button v-if="ip && auth.can('vmta:write')" type="button" :disabled="busy" @click="check">
          {{ busy ? 'Checking…' : 'Check now' }}
        </button>
      </template>
    </PageHeader>
    <p class="back"><router-link to="/outbound/sending-ips">All sending IPs</router-link></p>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-if="!ip && !error" class="soft">Loading…</p>

    <template v-if="ip">
      <div class="source-links">
        <RouterLink :to="{ path: '/outbound/vmtas', query: scope }">VMTA configuration</RouterLink>
        <a href="#source-providers">Provider statistics</a>
        <RouterLink v-if="auth.can('mail:read')" :to="activity">Message activity</RouterLink>
      </div>
      <div class="columns">
        <div class="card">
          <h3>Sending identity</h3>
          <p>{{ ip.enabled ? 'Enabled' : 'Disabled' }} · EHLO {{ ip.ehlo_domain || 'unspecified' }}</p>
          <p v-if="!dependencies" role="status">Loading dependencies…</p>
          <template v-else>
            <p v-if="!dependencies.groups.length">No known group memberships.</p>
            <ul v-else aria-label="Group memberships">
              <li v-for="group in dependencies.groups" :key="group.id">
                <RouterLink :to="{ path: '/outbound/groups', query: scope }">{{ group.name }}</RouterLink>
                <span v-if="!group.enabled" class="soft"> · Disabled</span>
              </li>
            </ul>
            <ul v-if="dependencies.rules.length" aria-label="Routing rules">
              <li v-for="rule in dependencies.rules" :key="rule.id">
                <RouterLink :to="{ path: '/outbound/routing', query: { rule: rule.name } }">{{ rule.name }}</RouterLink>
                <span v-if="!rule.enabled" class="soft"> · Disabled</span>
              </li>
            </ul>
            <p v-if="dependencies.defaultRoute">Default route · {{ dependencies.defaultRoute }}</p>
            <p v-if="dependencies.incomplete" role="status" class="soft">Dependency information is incomplete. Some routing or group data is unavailable.</p>
          </template>
        </div>
        <div class="card">
          <h3>State</h3>
          <p role="status">
            <span :class="['badge', IP_STATE[ip.state][1]]">{{ IP_STATE[ip.state][0] }}</span>
          </p>
          <ul v-if="ip.reasons.length">
            <li v-for="r in ip.reasons" :key="r">{{ r }}</li>
          </ul>
          <p class="soft">By the mail of the last 24 hours, blocklists and DNS.</p>
        </div>
        <div class="card">
          <h3>Blocklists and DNS</h3>
          <p v-if="!ip.checked_at">Not checked yet.</p>
          <template v-else>
            <p v-if="!ip.lists_asked || !ip.listed_on">No blocklist was asked: none is configured, or the address is not public.</p>
            <ul v-else-if="ip.listed_on.length">
              <li v-for="l in ip.listed_on" :key="l.zone">
                On <strong>{{ l.zone }}</strong> since {{ time(l.since) }}
                <span v-if="l.detail" class="soft sub">{{ l.detail }}</span>
              </li>
            </ul>
            <p v-else>{{ ip.unknown_lists?.length ? 'On no list that answered.' : 'On no list.' }}</p>
            <p v-if="ip.unknown_lists?.length" class="soft">No answer from {{ ip.unknown_lists.join(', ') }}.</p>
            <p v-if="ip.reverse_dns">
              <template v-if="ip.reverse_dns.status === 'ok'">Its name is {{ ip.reverse_dns.name }}, which leads back to it.</template>
              <template v-else>{{ ip.reverse_dns.detail }}</template>
            </p>
            <p class="soft">Checked {{ time(ip.checked_at) }}.</p>
          </template>
        </div>
      </div>
      <LimitBreakdown :key="ip.vmta_id" :vmta-id="ip.vmta_id" />
      <div class="card block">
        <RouterLink :to="{ path: '/outbound/warmup', query: { ...scope, schedule: ip.warmup?.id } }">Open in Warm-up</RouterLink>
        <Warmup :key="ip.vmta_id" :vmta-id="ip.vmta_id" @changed="show(fetchSendingIp)" />
      </div>

      <div id="source-providers" class="card block">
        <h3>By provider</h3>
        <label class="period">
          Time
          <select v-model="period">
            <option v-for="p in PERIODS" :key="p.value" :value="p.value">{{ p.label }}</option>
          </select>
        </label>
        <p v-if="!ip.providers.length">No mail was sent in this time.</p>
        <RateTable v-else label="Provider" :rows="ip.providers" :deferrals="ip.deferrals_since !== null" />
      </div>

    </template>
  </section>
</template>

<style scoped>
.back {
  margin-bottom: 1rem;
}
.source-links { display: flex; flex-wrap: wrap; gap: .75rem; margin-bottom: 1rem; }
.card p,
.card ul {
  margin-bottom: 0.5rem;
}
.columns {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(16rem, 100%), 1fr));
  gap: 1rem;
  margin-bottom: 1rem;
}
.card {
  min-width: 0;
  overflow-wrap: anywhere;
}
.card h3 {
  margin-top: 0;
}
.block {
  margin-bottom: 1rem;
}
.period {
  display: grid;
  gap: 0.25rem;
  max-width: 14rem;
  margin-bottom: 1rem;
}
ul {
  display: grid;
  gap: 0.4rem;
  margin: 0;
  padding: 0;
  list-style: none;
}
.sub {
  display: block;
}
.soft {
  color: var(--color-ink-soft);
  font-size: 0.85rem;
}
</style>
