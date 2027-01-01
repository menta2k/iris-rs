<script setup lang="ts">
import { reactive, ref, watch } from 'vue'
import { apiFetch, ApiError } from '../../services/http'
import { useViewQuery } from '../../composables/useViewQuery'
import { useLatestRequest } from '../../composables/useLatestRequest'
import PageHeader from '../../components/PageHeader.vue'

interface Check {
  ok: boolean
}
interface DomainCheckResult {
  domain: string
  ready: boolean
  checks: {
    mx: Check & { hosts: string[] }
    spf: Check
    dkim: Check & { selector: string; name: string }
  }
}

const view = useViewQuery()
const request = useLatestRequest()
const form = reactive({ domain: view.get('domain'), selector: view.get('selector') || 'default' })
const result = ref<DomainCheckResult | null>(null)
const error = ref('')
const busy = ref(false)
watch(() => [view.get('domain'), view.get('selector')], ([domain, selector], [previousDomain, previousSelector]) => {
  if (domain === previousDomain && selector === previousSelector) return
  request.cancel()
  busy.value = false
  error.value = ''
  result.value = null
  form.domain = domain
  form.selector = selector || 'default'
})

function messageOf(e: unknown): string {
  if (e instanceof ApiError) return e.message
  return e instanceof Error ? e.message : 'Unexpected error'
}

async function check(): Promise<void> {
  const turn = request.begin()
  error.value = ''
  busy.value = true
  result.value = null
  try {
    const reply = await apiFetch<{ data: DomainCheckResult }>('/domain-check', {
      method: 'POST', signal: turn.signal,
      body: { domain: form.domain, selector: form.selector },
    })
    if (turn.current()) result.value = reply.data
  } catch (e: unknown) {
    if (turn.current()) error.value = messageOf(e)
  } finally {
    if (turn.current()) busy.value = false
  }
}

function mark(ok: boolean): string {
  return ok ? '✓' : '✗'
}
</script>

<template>
  <section>
    <PageHeader title="Domain Bounce Readiness" description="Run a manual DNS check for any domain. Results here are separate from periodic health checks." />
    <p v-if="error" class="error" role="alert">{{ error }}</p>

    <form class="card check" @submit.prevent="check">
      <label>Domain <input v-model="form.domain" type="text" placeholder="example.com" required /></label>
      <label>DKIM selector <input v-model="form.selector" type="text" /></label>
      <button type="submit" :disabled="busy">{{ busy ? 'Checking…' : 'Check' }}</button>
    </form>

    <div v-if="result" class="card result">
      <h3 class="result-head">
        {{ result.domain }}
        <span :class="['badge', result.ready ? 'badge-ok' : 'badge-off']">
          {{ result.ready ? 'Ready' : 'Not ready' }}
        </span>
      </h3>
      <ul>
        <li>
          <span :class="result.checks.mx.ok ? 'ok' : 'bad'">{{ mark(result.checks.mx.ok) }}</span>
          <span><strong>MX</strong>
            <span v-if="result.checks.mx.hosts.length" class="detail">{{ result.checks.mx.hosts.join(', ') }}</span>
          </span>
        </li>
        <li>
          <span :class="result.checks.spf.ok ? 'ok' : 'bad'">{{ mark(result.checks.spf.ok) }}</span>
          <span><strong>SPF</strong></span>
        </li>
        <li>
          <span :class="result.checks.dkim.ok ? 'ok' : 'bad'">{{ mark(result.checks.dkim.ok) }}</span>
          <span><strong>DKIM</strong> <span class="detail">{{ result.checks.dkim.name }}</span></span>
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.check {
  display: flex;
  gap: 0.75rem;
  align-items: end;
  margin-bottom: 1.5rem;
  flex-wrap: wrap;
}
.check label {
  flex: 1;
  min-width: 12rem;
}
.result {
  max-width: 34rem;
}
.result-head {
  display: flex;
  align-items: center;
  gap: 0.6rem;
}
.result ul {
  list-style: none;
  padding: 0;
  margin: 0.5rem 0 0;
  display: grid;
  gap: 0.5rem;
}
.result li {
  display: flex;
  gap: 0.6rem;
  align-items: baseline;
}
.detail {
  color: var(--color-ink-soft);
  font-size: 0.8125rem;
  margin-left: 0.3rem;
}
</style>
