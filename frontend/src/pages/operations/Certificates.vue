<script setup lang="ts">
import { ask } from '../../services/feedback'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import AcmeAccountCard from '../../components/AcmeAccountCard.vue'
import DnsProvidersCard from '../../components/DnsProvidersCard.vue'
import IntegrationBadge from '../../components/IntegrationBadge.vue'
import PageHeader from '../../components/PageHeader.vue'
import {
  deleteCertificate,
  getAccount,
  listCertificates,
  listDnsProviders,
  renewCertificate,
  requestCertificate,
  type AcmeAccount,
  type Certificate,
  type DnsProvider,
} from '../../services/certificates'
import { useAuthStore } from '../../stores/auth'

const REFRESH_MS = 5_000

const canWrite = computed(() => useAuthStore().can('settings:write'))
const certificates = ref<Certificate[]>([])
const account = ref<AcmeAccount | null>(null)
const providers = ref<DnsProvider[]>([])
const domain = ref('')
const provider = ref('')
const problem = ref('')
const note = ref('')
const setupChanges = ref(0)
let timer: ReturnType<typeof setInterval> | undefined

const BADGES: Record<Certificate['status'], string> = {
  active: 'badge-ok',
  pending: 'badge-off',
  simulated: 'badge-warn',
  failed: 'badge-bad',
  expired: 'badge-bad',
}

async function attempt(action: () => Promise<void>): Promise<void> {
  problem.value = note.value = ''
  try {
    await action()
  } catch (e: unknown) {
    problem.value = e instanceof Error ? e.message : 'Unexpected error'
  }
}

async function loadCertificates(): Promise<void> {
  certificates.value = await listCertificates()
}

const loadSetup = (): Promise<void> =>
  attempt(async () => {
    ;[account.value, providers.value] = await Promise.all([getAccount(), listDnsProviders()])
    setupChanges.value += 1
  })

const request = (): Promise<void> =>
  attempt(async () => {
    const created = await requestCertificate(domain.value, provider.value || null)
    note.value = `Requested ${created.domain}. This usually takes a minute or two.`
    domain.value = ''
    await loadCertificates()
  })

const renew = (c: Certificate): Promise<void> =>
  attempt(async () => {
    await renewCertificate(c.id)
    note.value = `Requested a new certificate for ${c.domain}.`
    await loadCertificates()
  })

const remove = (c: Certificate): Promise<void> =>
  attempt(async () => {
    const question = `Delete the certificate for ${c.domain}? It is no longer renewed. The files stay on the nodes.`
    if (!(await ask(question, 'Delete certificate'))) return
    await deleteCertificate(c.id)
    await loadCertificates()
  })

const date = (time: string | null): string => (time ? new Date(time).toLocaleString() : '—')

onMounted(() => {
  void loadSetup()
  void attempt(loadCertificates)
  timer = setInterval(() => {
    // Quietly: a passing problem should not replace a message about an action.
    loadCertificates().catch(() => undefined)
  }, REFRESH_MS)
})
onUnmounted(() => clearInterval(timer))
</script>

<template>
  <section>
    <PageHeader
      title="TLS Certificates"
      description="Certificates for your mail hosts, obtained through Cloudflare DNS, installed on every node and renewed automatically before they expire."
    >
      <template #actions>
        <IntegrationBadge name="certificates" :refresh-key="setupChanges" />
      </template>
    </PageHeader>
    <p v-if="problem" class="error" role="alert">{{ problem }}</p>
    <p v-if="note" role="status">{{ note }}</p>

    <div class="setup-grid">
      <AcmeAccountCard :account="account" :can-write="canWrite" @saved="loadSetup" />
      <DnsProvidersCard :providers="providers" :can-write="canWrite" @changed="loadSetup" />
      <form
        v-if="canWrite"
        class="card setup"
        aria-label="Request a certificate"
        @submit.prevent="request"
      >
        <h3>3. Request a certificate</h3>
        <label>
          <span>Mail host</span>
          <input v-model="domain" type="text" required placeholder="mx1.example.com" />
        </label>
        <label v-if="providers.length > 1">
          <span>Cloudflare access</span>
          <select v-model="provider" required>
            <option v-for="p in providers" :key="p.id" :value="p.id">{{ p.name }}</option>
          </select>
        </label>
        <p class="hint">
          When it is active, enter the two file paths below in the listener and apply the
          configuration. Renewals need nothing more.
        </p>
        <button type="submit">Request</button>
      </form>
    </div>

    <div class="card table-card">
      <table>
        <thead>
          <tr>
            <th>Mail host</th>
            <th>Status</th>
            <th>Expires</th>
            <th>Files on every node</th>
            <th aria-label="Actions"></th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="c in certificates" :key="c.id">
            <td>{{ c.domain }}</td>
            <td>
              <span :class="['badge', BADGES[c.status]]">{{ c.status }}</span>
              <p v-if="c.last_error" class="reason">
                {{ c.status === 'active' ? 'Renewal failed' : 'Failed' }}: {{ c.last_error }}
                <template v-if="c.next_attempt_at">
                  Next try {{ date(c.next_attempt_at) }}.
                </template>
              </p>
            </td>
            <td>{{ date(c.expires_at) }}</td>
            <td class="mono">
              <template v-if="c.fingerprint">{{ c.cert_path }}<br />{{ c.key_path }}</template>
              <template v-else>—</template>
            </td>
            <td class="actions">
              <template v-if="canWrite">
                <button type="button" class="btn-ghost small" @click="renew(c)">
                  {{ c.status === 'active' ? 'Renew' : 'Try now' }}
                </button>
                <button type="button" class="btn-ghost small" @click="remove(c)">Delete</button>
              </template>
            </td>
          </tr>
          <tr v-if="certificates.length === 0">
            <td colspan="5" class="empty">No certificates yet.</td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>

<style scoped>
.setup-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(17rem, 1fr));
  gap: 1rem;
  margin-bottom: 1.25rem;
}
:deep(.setup),
:deep(.setup form) {
  display: grid;
  gap: 0.75rem;
  align-content: start;
}
:deep(.setup h3),
:deep(.setup p) {
  margin: 0;
}
:deep(.setup button[type='submit']) {
  justify-self: start;
}
:deep(.hint) {
  font-size: 0.8125rem;
  color: var(--color-ink-soft);
}
:deep(.plain) {
  list-style: none;
  margin: 0;
  padding: 0;
}
:deep(.plain li) {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}
:deep(.plain li span) {
  flex: 1;
}
.table-card {
  padding: 0;
  overflow-x: auto;
}
.reason {
  margin: 0.35rem 0 0;
  max-width: 28rem;
  font-size: 0.8125rem;
  color: var(--color-danger);
}
.mono {
  font-family: var(--font-mono);
  font-size: 0.75rem;
  user-select: all;
}
.actions button + button {
  margin-left: 0.5rem;
}
.actions {
  text-align: right;
  white-space: nowrap;
}
.empty {
  color: var(--color-ink-soft);
  text-align: center;
}
</style>
